//! Shared Analog Creative Knowledge Base for GUI, CLI, and MCP AI agents.
//!
//! Encodes structured film stocks, paper/print substrates mapped to the 14 built-in
//! seamless textures, darkroom/optical analog processes, and the 15 coupled analog
//! recipe rules derived from physical darkroom & PSB signal-chain analysis.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::analysis::ImageAnalysis;
use crate::textures::TextureLuminanceClass;

/// Filter category for [`search_knowledge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeCategory {
    FilmStock,
    PaperSubstrate,
    AnalogProcess,
    RecipeRule,
}

impl KnowledgeCategory {
    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "film" | "stock" | "film_stock" | "stocks" => Some(Self::FilmStock),
            "paper" | "substrate" | "paper_substrate" | "textures" => Some(Self::PaperSubstrate),
            "process" | "analog_process" | "processes" => Some(Self::AnalogProcess),
            "rule" | "rules" | "recipe_rule" | "recipe_rules" => Some(Self::RecipeRule),
            _ => None,
        }
    }
}

/// Curated analog film stock reference entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilmStockEntry {
    pub id: String,
    pub name: String,
    pub format: String,
    pub iso: u32,
    pub is_bw: bool,
    pub base_profile_id: String,
    pub recommended_texture_id: String,
    pub moods: Vec<String>,
    pub palette_signature: String,
    pub contrast_character: String,
    pub grain_character: String,
    pub skin_safety: String,
    pub best_for: Vec<String>,
}

/// Curated paper & physical print substrate entry mapped to built-in textures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaperSubstrateEntry {
    pub id: String,
    pub name: String,
    pub primary_texture_id: String,
    pub secondary_texture_id: Option<String>,
    pub luma_class: TextureLuminanceClass,
    pub recommended_stack_mode: String,
    pub tint_ideas: Vec<String>,
    pub moods: Vec<String>,
    pub description: String,
}

/// Curated analog optical / darkroom / print process entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnalogProcessEntry {
    pub id: String,
    pub name: String,
    pub stage_hint: String,
    pub recommended_layers: Vec<String>,
    pub moods: Vec<String>,
    pub description: String,
    pub pitfalls: String,
}

/// Actionable coupled analog recipe rule (e.g. Blend-If headroom + post-texture LUT).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoupledRecipeRule {
    pub id: String,
    pub title: String,
    pub stage_order: String,
    pub summary: String,
    pub mechanism: String,
    pub parameter_guidance: String,
}

/// Complete shared Creative Knowledge Base snapshot (JSON-serializable for MCP/CLI).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreativeKnowledgeBase {
    pub film_stocks: Vec<FilmStockEntry>,
    pub paper_substrates: Vec<PaperSubstrateEntry>,
    pub analog_processes: Vec<AnalogProcessEntry>,
    pub recipe_rules: Vec<CoupledRecipeRule>,
}

/// Filtered search result returned by [`search_knowledge`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeSearchResult {
    pub query: Option<String>,
    pub category: Option<KnowledgeCategory>,
    pub mood: Option<String>,
    pub film_stocks: Vec<FilmStockEntry>,
    pub paper_substrates: Vec<PaperSubstrateEntry>,
    pub analog_processes: Vec<AnalogProcessEntry>,
    pub recipe_rules: Vec<CoupledRecipeRule>,
}

impl KnowledgeSearchResult {
    pub fn total_hits(&self) -> usize {
        self.film_stocks.len()
            + self.paper_substrates.len()
            + self.analog_processes.len()
            + self.recipe_rules.len()
    }
}

/// Tailored recommendation produced by [`suggest_looks_for_analysis`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookSuggestion {
    pub look_id: String,
    pub look_name: String,
    pub score: f32,
    pub suggested_intensity: f32,
    pub recommended_stock_id: String,
    pub recommended_substrate_id: String,
    pub rationale: String,
    pub suggested_layers: Vec<String>,
    pub guardrails: Vec<String>,
}

/// Returns the process-wide static [`CreativeKnowledgeBase`].
pub fn creative_knowledge_base() -> &'static CreativeKnowledgeBase {
    static KB: OnceLock<CreativeKnowledgeBase> = OnceLock::new();
    KB.get_or_init(build_knowledge_base)
}

fn build_knowledge_base() -> CreativeKnowledgeBase {
    let s = |v: &str| v.to_owned();
    let sv = |items: &[&str]| items.iter().map(|i| (*i).to_owned()).collect::<Vec<_>>();

    let film_stocks = vec![
        FilmStockEntry {
            id: s("portra_400"),
            name: s("Portra 400"),
            format: s("35mm / 120 Color Negative"),
            iso: 400,
            is_bw: false,
            base_profile_id: s("warm_portra"),
            recommended_texture_id: s("paper_cotton_rag"),
            moods: sv(&["warm", "editorial", "portrait", "golden", "soft"]),
            palette_signature: s(
                "Creamy amber highlights, peach-faithful skin tones, gentle olive-shifted greens",
            ),
            contrast_character: s(
                "Wide highlight latitude with soft shoulder and open matte shadows",
            ),
            grain_character: s("Fine tabular grain with organic midtone clumping"),
            skin_safety: s("Gold-standard portrait stock; avoids orange/red oversaturation"),
            best_for: sv(&["portraits", "weddings", "daylight editorial", "lifestyle"]),
        },
        FilmStockEntry {
            id: s("gold_200"),
            name: s("Gold 200"),
            format: s("35mm Color Negative"),
            iso: 200,
            is_bw: false,
            base_profile_id: s("warm_portra"),
            recommended_texture_id: s("grain_fine_35mm"),
            moods: sv(&["nostalgic", "warm", "sunny", "retro", "summer"]),
            palette_signature: s(
                "Sun-kissed golden yellows, rich warm reds, turquoise-leaning skies",
            ),
            contrast_character: s("Medium-punchy consumer negative with lively saturation"),
            grain_character: s("Visible crisp 35mm grain that warms shadow transitions"),
            skin_safety: s("Warm golden cast; watch yellow saturation on close-up portraits"),
            best_for: sv(&["travel", "golden hour", "nostalgic street", "sunlit scenes"]),
        },
        FilmStockEntry {
            id: s("ektar_100"),
            name: s("Ektar 100"),
            format: s("35mm / 120 Color Negative"),
            iso: 100,
            is_bw: false,
            base_profile_id: s("landscape_crisp"),
            recommended_texture_id: s("grain_velvet_matte"),
            moods: sv(&["vivid", "crisp", "landscape", "bold", "clean"]),
            palette_signature: s(
                "Ultra-saturated crimson reds, cobalt skies, cool neutral shadows",
            ),
            contrast_character: s("High punch and deep blacks with crisp micro-contrast"),
            grain_character: s("Ultra-fine near-grainfree velvet emulsion"),
            skin_safety: s("Can push skin overly red; protect orange/red saturation on portraits"),
            best_for: sv(&["landscapes", "architecture", "automotive", "vivid travel"]),
        },
        FilmStockEntry {
            id: s("cinestill_800t"),
            name: s("CineStill 800T"),
            format: s("35mm Tungsten Motion-Picture (Remjet Removed)"),
            iso: 800,
            is_bw: false,
            base_profile_id: s("tungsten_cine"),
            recommended_texture_id: s("grain_high_iso"),
            moods: sv(&["nocturnal", "neon", "cinematic", "moody", "cool"]),
            palette_signature: s(
                "Cool cyan-teal tungsten balance with electric red/amber highlight halation",
            ),
            contrast_character: s("Cinematic S-curve with deep teal shadows and glowing speculars"),
            grain_character: s("Crisp high-ISO motion-picture grain"),
            skin_safety: s("Cool ambient cast; warm midtones slightly when faces sit under neon"),
            best_for: sv(&[
                "night street",
                "neon signs",
                "rain reflections",
                "low-light cinema",
            ]),
        },
        FilmStockEntry {
            id: s("trix_400"),
            name: s("Tri-X 400"),
            format: s("35mm / 120 Panchromatic B&W"),
            iso: 400,
            is_bw: true,
            base_profile_id: s("acros_mono"),
            recommended_texture_id: s("grit_xerox_reticulation"),
            moods: sv(&["gritty", "documentary", "bw", "street", "high-contrast"]),
            palette_signature: s(
                "Classic silver monochrome with luminous highlights and gritty blacks",
            ),
            contrast_character: s(
                "Punchy photojournalistic contrast with strong midtone separation",
            ),
            grain_character: s(
                "Iconic cubic silver-halide grit that scales up dramatically when pushed",
            ),
            skin_safety: s("Slightly lifts warm skin via red channel sensitivity"),
            best_for: sv(&[
                "street photography",
                "documentary",
                "concerts",
                "zine prints",
            ]),
        },
        FilmStockEntry {
            id: s("hp5_plus_400"),
            name: s("HP5+ 400"),
            format: s("35mm / 120 Panchromatic B&W"),
            iso: 400,
            is_bw: true,
            base_profile_id: s("acros_mono"),
            recommended_texture_id: s("paper_baryta_tooth"),
            moods: sv(&["classic", "bw", "timeless", "editorial", "silver-gelatin"]),
            palette_signature: s(
                "Broad silver-gelatin midtone scale with gentle warm-paper darkroom tone",
            ),
            contrast_character: s("Forgiving wide latitude with smooth highlight roll-off"),
            grain_character: s("Pleasant traditional medium grain with soft edges"),
            skin_safety: s("Very flattering smooth tonal transitions across portraits"),
            best_for: sv(&[
                "editorial b&w",
                "portraits",
                "fine-art baryta prints",
                "everyday documentary",
            ]),
        },
        FilmStockEntry {
            id: s("delta_3200"),
            name: s("Delta 3200"),
            format: s("35mm Ultra-High-Speed B&W"),
            iso: 3200,
            is_bw: true,
            base_profile_id: s("acros_mono"),
            recommended_texture_id: s("grain_heavy_emulsion"),
            moods: sv(&["raw", "nocturnal", "bw", "gritty", "atmospheric"]),
            palette_signature: s("Smoky charcoal shadows and soft silver highlights"),
            contrast_character: s(
                "Low-to-medium inherent contrast that benefits from post-LUT toe crush",
            ),
            grain_character: s("Heavy sculptural popcorn grain and organic darkroom fog"),
            skin_safety: s("Soft grain texture flatters moody low-key portraits"),
            best_for: sv(&[
                "low light",
                "live music",
                "abstract rain",
                "lo-fi editorial",
            ]),
        },
        FilmStockEntry {
            id: s("velvia_50"),
            name: s("Velvia 50"),
            format: s("35mm / 120 Color Reversal Slide"),
            iso: 50,
            is_bw: false,
            base_profile_id: s("vivid_velvia"),
            recommended_texture_id: s("grain_velvet_matte"),
            moods: sv(&["vivid", "dramatic", "landscape", "saturated", "slide"]),
            palette_signature: s(
                "Jewel-toned emerald greens, magenta-kissed sunsets, sapphire blues",
            ),
            contrast_character: s(
                "Steep slide-film contrast with narrow shadow latitude and rich D-max",
            ),
            grain_character: s("Razor-fine dye-cloud structure"),
            skin_safety: s("Too vivid/magenta for most portraits; keep intensity <= 0.55 on faces"),
            best_for: sv(&["landscapes", "twilight", "foliage", "dramatic nature"]),
        },
        FilmStockEntry {
            id: s("provia_100f"),
            name: s("Provia 100F"),
            format: s("35mm / 120 Color Reversal Slide"),
            iso: 100,
            is_bw: false,
            base_profile_id: s("pro_standard"),
            recommended_texture_id: s("paper_laid_vertical"),
            moods: sv(&["clean", "slide", "neutral", "crisp", "editorial"]),
            palette_signature: s(
                "Faithful neutral-cool slide colors with pure whites and subtle blue shadow cast",
            ),
            contrast_character: s("Balanced slide punch with cleaner shadow retention than Velvia"),
            grain_character: s("Extremely fine uniform tabular grain"),
            skin_safety: s("Clean accurate skin tones when exposure is nailed"),
            best_for: sv(&[
                "product",
                "architecture",
                "editorial fashion",
                "daylight travel",
            ]),
        },
        FilmStockEntry {
            id: s("superia_400"),
            name: s("Superia 400"),
            format: s("35mm 4-Layer Color Negative"),
            iso: 400,
            is_bw: false,
            base_profile_id: s("classic_chrome"),
            recommended_texture_id: s("grain_fine_35mm"),
            moods: sv(&["retro", "street", "emerald", "everyday", "analog"]),
            palette_signature: s(
                "Signature cool-emerald shadows, magenta-neutral midtones, punchy greens",
            ),
            contrast_character: s("Crisp everyday contrast with lively shadow color separation"),
            grain_character: s("Characteristic crisp 400-speed color negative grain"),
            skin_safety: s("Balance green shadow cast so skin stays warm-neutral"),
            best_for: sv(&[
                "street",
                "fluorescent interiors",
                "everyday 35mm",
                "urban foliage",
            ]),
        },
        FilmStockEntry {
            id: s("pro_400h"),
            name: s("Pro 400H"),
            format: s("120 / 35mm Pastel Color Negative"),
            iso: 400,
            is_bw: false,
            base_profile_id: s("soft_astia"),
            recommended_texture_id: s("paper_cotton_rag"),
            moods: sv(&["pastel", "airy", "ethereal", "cool", "portrait"]),
            palette_signature: s(
                "Airy mint-cyan highlights, soft pastel blues, delicate porcelain skin",
            ),
            contrast_character: s("Low-contrast overexposed-friendly pastel curve"),
            grain_character: s("Soft fine grain that vanishes in luminous highlights"),
            skin_safety: s("Exceptional luminous skin rendering; avoid heavy shadow crush"),
            best_for: sv(&[
                "airy portraits",
                "coastal daylight",
                "pastel fashion",
                "overcast editorial",
            ]),
        },
        FilmStockEntry {
            id: s("acros_100_ii"),
            name: s("Acros 100 II"),
            format: s("35mm / 120 Orthopanchromatic B&W"),
            iso: 100,
            is_bw: true,
            base_profile_id: s("acros_mono"),
            recommended_texture_id: s("paper_baryta_tooth"),
            moods: sv(&["architectural", "crisp", "bw", "minimal", "fine-art"]),
            palette_signature: s(
                "Deep obsidian blacks, crisp metallic midtones, darkened blue skies",
            ),
            contrast_character: s("Sculptural micro-contrast with smooth deep shadow gradation"),
            grain_character: s("World-class ultra-fine silver grain"),
            skin_safety: s("Clean high-definition monochrome skin rendering"),
            best_for: sv(&[
                "architecture",
                "still life",
                "fine-art monochrome",
                "long exposures",
            ]),
        },
        FilmStockEntry {
            id: s("kodachrome_64"),
            name: s("Kodachrome 64"),
            format: s("35mm Archival Slide Emulsion"),
            iso: 64,
            is_bw: false,
            base_profile_id: s("classic_chrome"),
            recommended_texture_id: s("paper_laid_vertical"),
            moods: sv(&["documentary", "archival", "warm", "classic", "editorial"]),
            palette_signature: s(
                "Deep crimson reds, warm amber highlights, restrained muted slate blues/greens",
            ),
            contrast_character: s("Firm iconic archival contrast with authoritative blacks"),
            grain_character: s("Tight crisp micro-grain with razor acutance"),
            skin_safety: s("Rich warm bronze skin tones; avoid excessive contrast boost"),
            best_for: sv(&["documentary", "americana", "street", "editorial essays"]),
        },
        FilmStockEntry {
            id: s("polaroid_sx70"),
            name: s("Polaroid SX-70"),
            format: s("Integral Instant Film"),
            iso: 160,
            is_bw: false,
            base_profile_id: s("editorial_neutral"),
            recommended_texture_id: s("paper_mottled_pulp"),
            moods: sv(&["instant", "nostalgic", "dreamy", "lo-fi", "warm"]),
            palette_signature: s(
                "Creamy yellowed highlights, milky teal-brown shadows, muted dreamy pastels",
            ),
            contrast_character: s(
                "Soft low dynamic range with lifted matte blacks and gentle highlight bloom",
            ),
            grain_character: s("Soft mottled chemical diffusion rather than sharp silver grain"),
            skin_safety: s("Soft painterly skin; keep saturation restrained"),
            best_for: sv(&[
                "intimate portraits",
                "still life",
                "instant frame prints",
                "nostalgic diaries",
            ]),
        },
        FilmStockEntry {
            id: s("instax_wide"),
            name: s("Instax Wide"),
            format: s("Modern Integral Instant Film"),
            iso: 800,
            is_bw: false,
            base_profile_id: s("portrait_natural"),
            recommended_texture_id: s("paper_cotton_rag"),
            moods: sv(&["instant", "playful", "crisp", "bright", "flash"]),
            palette_signature: s(
                "Clean cool-white border contrast, snappy flash highlights, vibrant primaries",
            ),
            contrast_character: s("Snappy modern instant contrast with crisp black anchor"),
            grain_character: s("Clean subtle glossy diffusion"),
            skin_safety: s("Direct-flash friendly bright skin tones"),
            best_for: sv(&["events", "flash portraits", "casual snapshots", "diptychs"]),
        },
        FilmStockEntry {
            id: s("ortho_80_bw"),
            name: s("Ortho 80 B&W"),
            format: s("35mm / Sheet Orthochromatic B&W"),
            iso: 80,
            is_bw: true,
            base_profile_id: s("acros_mono"),
            recommended_texture_id: s("fiber_brushed_horizontal"),
            moods: sv(&["dramatic", "vintage", "bw", "wet-plate", "sculptural"]),
            palette_signature: s(
                "Red-blind tonal response: darkened lips/freckles, bright luminous skies",
            ),
            contrast_character: s("Dramatic high-definition tonal sculpting"),
            grain_character: s("Fine archival engraving-like grain"),
            skin_safety: s("Emphasizes skin texture and freckles (classic character portraits)"),
            best_for: sv(&["character portraits", "botanicals", "historical aesthetics"]),
        },
        FilmStockEntry {
            id: s("lomochrome_purple"),
            name: s("LomoChrome Purple"),
            format: s("35mm Experimental Color-Shift Negative"),
            iso: 400,
            is_bw: false,
            base_profile_id: s("vivid_velvia"),
            recommended_texture_id: s("grain_heavy_emulsion"),
            moods: sv(&["surreal", "experimental", "psychedelic", "art", "violet"]),
            palette_signature: s(
                "Greens shift to deep violet/plum while skin and warm yellows stay anchored",
            ),
            contrast_character: s("Punchy experimental negative contrast"),
            grain_character: s("Pronounced organic analog grain"),
            skin_safety: s(
                "Preserves warm skin tones surprisingly well while transforming foliage",
            ),
            best_for: sv(&["foliage landscapes", "album art", "experimental fashion"]),
        },
        FilmStockEntry {
            id: s("aerochrome_ir"),
            name: s("Aerochrome IR"),
            format: s("35mm False-Color Infrared Slide"),
            iso: 400,
            is_bw: false,
            base_profile_id: s("vivid_velvia"),
            recommended_texture_id: s("grain_high_iso"),
            moods: sv(&["surreal", "infrared", "crimson", "dramatic", "editorial"]),
            palette_signature: s(
                "Chlorophyll foliage turns blazing crimson-magenta against deep indigo skies",
            ),
            contrast_character: s("High-impact graphic slide contrast"),
            grain_character: s("Crisp vintage aerial-survey grain"),
            skin_safety: s("Stylized porcelain-amber skin; artistic effect stock"),
            best_for: sv(&["forests", "architectural contrast", "editorial fantasy"]),
        },
        FilmStockEntry {
            id: s("warm_editorial_print"),
            name: s("Warm Editorial Print"),
            format: s("Darkroom RA-4 Matte Color Print"),
            iso: 200,
            is_bw: false,
            base_profile_id: s("editorial_neutral"),
            recommended_texture_id: s("paper_cotton_rag"),
            moods: sv(&["editorial", "matte", "warm", "gallery", "refined"]),
            palette_signature: s(
                "Paper-white cap at 0.94, warm parchment highlights, velvety sepia-neutral shadows",
            ),
            contrast_character: s(
                "Restrained gallery-print contrast with coupled texture-lift + toe crush",
            ),
            grain_character: s("Dual-scale neutral-50% soft-light substrate + cotton paper tooth"),
            skin_safety: s("Designed specifically for fashion and editorial skin fidelity"),
            best_for: sv(&[
                "magazine editorials",
                "lookbooks",
                "gallery prints",
                "portraits",
            ]),
        },
        FilmStockEntry {
            id: s("cine_green_noir"),
            name: s("Cine Green Noir"),
            format: s("35mm Bleach-Bypass Motion Print"),
            iso: 500,
            is_bw: false,
            base_profile_id: s("tungsten_cine"),
            recommended_texture_id: s("fiber_brushed_horizontal"),
            moods: sv(&["cinema", "noir", "moody", "gritty", "green"]),
            palette_signature: s(
                "Emerald-slate shadow cast, desaturated metallic midtones, amber-sodium highlights",
            ),
            contrast_character: s("Steep bleach-bypass contrast with rich crushed shadow toe"),
            grain_character: s("Tactile brushed emulsion texture + heavy 35mm cinema grain"),
            skin_safety: s("Keep midtone warmth balanced to avoid sickly green skin"),
            best_for: sv(&[
                "night cinema",
                "urban rain",
                "thriller stills",
                "moody portraiture",
            ]),
        },
    ];

    let paper_substrates = vec![
        PaperSubstrateEntry {
            id: s("cotton_rag_fine_art"),
            name: s("Cotton Rag Fine Art"),
            primary_texture_id: s("paper_cotton_rag"),
            secondary_texture_id: Some(s("base_organic_grain")),
            luma_class: TextureLuminanceClass::BrightPaper,
            recommended_stack_mode: s("paper_burn"),
            tint_ideas: sv(&[
                "warm parchment [1.0, 0.98, 0.93]",
                "gallery neutral [1.0, 1.0, 1.0]",
            ]),
            moods: sv(&["editorial", "warm", "fine-art", "matte", "gallery"]),
            description: s(
                "Bright archival cotton rag tooth ideal for matte editorial color prints and cyanotypes.",
            ),
        },
        PaperSubstrateEntry {
            id: s("silver_gelatin_baryta"),
            name: s("Silver-Gelatin Baryta"),
            primary_texture_id: s("paper_baryta_tooth"),
            secondary_texture_id: Some(s("base_organic_grain")),
            luma_class: TextureLuminanceClass::Midtone,
            recommended_stack_mode: s("paper_burn"),
            tint_ideas: sv(&[
                "warm selenium [0.98, 0.95, 0.93]",
                "cool fiber [0.95, 0.97, 1.0]",
            ]),
            moods: sv(&["bw", "classic", "timeless", "fine-art", "darkroom"]),
            description: s(
                "Midtone baryta fiber base delivering luminous blacks and subtle tactile paper tooth.",
            ),
        },
        PaperSubstrateEntry {
            id: s("handmade_mottled_pulp"),
            name: s("Handmade Mottled Pulp"),
            primary_texture_id: s("paper_mottled_pulp"),
            secondary_texture_id: Some(s("paper_cotton_rag")),
            luma_class: TextureLuminanceClass::Midtone,
            recommended_stack_mode: s("soft_weave"),
            tint_ideas: sv(&[
                "instant cream [1.0, 0.97, 0.90]",
                "risograph paper [0.99, 0.96, 0.89]",
            ]),
            moods: sv(&["instant", "painterly", "organic", "risograph", "dreamy"]),
            description: s(
                "Coarse darkroom wash clouds and handmade pulp mottling for organic analog character.",
            ),
        },
        PaperSubstrateEntry {
            id: s("archival_laid_roller"),
            name: s("Archival Laid Paper"),
            primary_texture_id: s("paper_laid_vertical"),
            secondary_texture_id: Some(s("fiber_brushed_horizontal")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "archival ivory [1.0, 0.98, 0.94]",
                "cool slate [0.93, 0.96, 1.0]",
            ]),
            moods: sv(&["documentary", "editorial", "archival", "clean"]),
            description: s(
                "Vertically laid roller texture; orthogonal cross-rotation builds authentic woven print depth.",
            ),
        },
        PaperSubstrateEntry {
            id: s("brushed_scanner_fiber"),
            name: s("Brushed Scanner Fiber"),
            primary_texture_id: s("fiber_brushed_horizontal"),
            secondary_texture_id: Some(s("grain_heavy_emulsion")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "cine teal [0.88, 0.98, 0.96]",
                "warm linen [1.0, 0.96, 0.90]",
            ]),
            moods: sv(&["cinema", "noir", "tactile", "analog", "moody"]),
            description: s(
                "Strong horizontal fiber anisotropy mimicking flatbed paper scans and woven emulsion backing.",
            ),
        },
        PaperSubstrateEntry {
            id: s("micro_ribbed_fleck"),
            name: s("Micro Ribbed & Flecked"),
            primary_texture_id: s("fiber_ribbed_micro"),
            secondary_texture_id: Some(s("grain_fine_35mm")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "expired amber [1.0, 0.92, 0.80]",
                "clean silver [0.96, 0.97, 0.99]",
            ]),
            moods: sv(&["lo-fi", "expired", "vintage", "editorial"]),
            description: s("Fine vertical micro-ribbing punctuated by sparse bright paper flecks."),
        },
        PaperSubstrateEntry {
            id: s("fine_35mm_emulsion"),
            name: s("Fine 35mm Emulsion Base"),
            primary_texture_id: s("grain_fine_35mm"),
            secondary_texture_id: Some(s("base_organic_grain")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "neutral silver [1.0, 1.0, 1.0]",
                "golden hour [1.0, 0.96, 0.88]",
            ]),
            moods: sv(&["classic", "warm", "clean", "nostalgic", "everyday"]),
            description: s(
                "Dark-base isotropic 35mm film grain ideal for multi-angle Screen + Special-8 Difference stacks.",
            ),
        },
        PaperSubstrateEntry {
            id: s("high_iso_negative_base"),
            name: s("High-ISO Negative Base"),
            primary_texture_id: s("grain_high_iso"),
            secondary_texture_id: Some(s("base_organic_grain")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "tungsten cyan [0.88, 0.96, 1.0]",
                "warm push [1.0, 0.94, 0.86]",
            ]),
            moods: sv(&["nocturnal", "neon", "street", "push", "cinematic"]),
            description: s(
                "Crisp high-ISO color negative micro-structure built for pushed night photography.",
            ),
        },
        PaperSubstrateEntry {
            id: s("velvet_matte_haze"),
            name: s("Velvet Matte Film Haze"),
            primary_texture_id: s("grain_velvet_matte"),
            secondary_texture_id: None,
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("single"),
            tint_ideas: sv(&[
                "velvet warm [1.0, 0.97, 0.94]",
                "cool matte [0.95, 0.97, 1.0]",
            ]),
            moods: sv(&["refined", "slide", "minimal", "clean", "portrait"]),
            description: s(
                "Ultra-subtle low-amplitude dark matte haze for slide stocks and clean studio portraiture.",
            ),
        },
        PaperSubstrateEntry {
            id: s("heavy_emulsion_patina"),
            name: s("Heavy Emulsion Patina"),
            primary_texture_id: s("grain_heavy_emulsion"),
            secondary_texture_id: Some(s("paper_mottled_pulp")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "sepia smoke [1.0, 0.93, 0.84]",
                "noir green [0.88, 0.98, 0.91]",
            ]),
            moods: sv(&["raw", "gritty", "expired", "noir", "atmospheric"]),
            description: s("Dual-scale coarse emulsion grit with soft macro patina clouds."),
        },
        PaperSubstrateEntry {
            id: s("xerox_toner_zine"),
            name: s("Xerox Toner Reticulation"),
            primary_texture_id: s("grit_xerox_reticulation"),
            secondary_texture_id: Some(s("base_halftone_screen")),
            luma_class: TextureLuminanceClass::DarkBase,
            recommended_stack_mode: s("screen_diff"),
            tint_ideas: sv(&[
                "newsprint [0.98, 0.96, 0.91]",
                "stark white [1.0, 1.0, 1.0]",
            ]),
            moods: sv(&["zine", "punk", "gritty", "graphic", "bw"]),
            description: s(
                "High-kurtosis darkroom reticulation and photocopier toner grit for underground zine looks.",
            ),
        },
        PaperSubstrateEntry {
            id: s("distressed_contact_sheet"),
            name: s("Distressed Scratched Print"),
            primary_texture_id: s("grit_scratched_print"),
            secondary_texture_id: Some(s("paper_baryta_tooth")),
            luma_class: TextureLuminanceClass::Midtone,
            recommended_stack_mode: s("paper_burn"),
            tint_ideas: sv(&[
                "archival proof [0.99, 0.96, 0.90]",
                "aged silver [0.95, 0.95, 0.93]",
            ]),
            moods: sv(&["distressed", "archival", "vintage", "contact-sheet", "raw"]),
            description: s(
                "High-contrast horizontal distressed print wear and micro-scratches for darkroom contact proofs.",
            ),
        },
    ];

    let analog_processes = vec![
        AnalogProcessEntry {
            id: s("push_plus_2"),
            name: s("Push Processing (+2 Stops)"),
            stage_hint: s("Pre-grade + Post-tonemap grain & LUT"),
            recommended_layers: sv(&[
                "tonal_headroom",
                "texture_stack",
                "analog_grain",
                "film_lut",
            ]),
            moods: sv(&["gritty", "high-contrast", "nocturnal", "street"]),
            description: s(
                "Underexpose 2 stops and extend development: boosts contrast, coarsens grain clumps, and deepens shadow toe.",
            ),
            pitfalls: s(
                "Watch highlight clipping on bright speculars; keep tonal_headroom highlight_pull >= 0.18.",
            ),
        },
        AnalogProcessEntry {
            id: s("pull_minus_1"),
            name: s("Pull Processing (-1 Stop)"),
            stage_hint: s("Pre-grade + Soft BaseSubstrate"),
            recommended_layers: sv(&["bloom", "base_substrate", "film_lut"]),
            moods: sv(&["pastel", "soft", "airy", "editorial", "portrait"]),
            description: s(
                "Overexpose 1 stop and shorten development: flattens contrast, opens shadows, and produces delicate pastel highlights.",
            ),
            pitfalls: s("Avoid heavy shadow_toe_crush; keep matte_white_cap around 0.95."),
        },
        AnalogProcessEntry {
            id: s("cross_process"),
            name: s("Cross-Process (E-6 in C-41)"),
            stage_hint: s("Pre-grade curves + Post-LUT"),
            recommended_layers: sv(&["chromatic_dispersion", "texture_stack", "film_lut"]),
            moods: sv(&["experimental", "retro", "bold", "editorial", "fashion"]),
            description: s(
                "Develops slide emulsion in C-41 negative chemistry: steep contrast, cyan/green shadows, and warm yellow/magenta highlights.",
            ),
            pitfalls: s(
                "Keep skin hue protected or reduce look intensity to 0.55..0.75 on portraits.",
            ),
        },
        AnalogProcessEntry {
            id: s("bleach_bypass"),
            name: s("Bleach Bypass (Silver Retention)"),
            stage_hint: s("Pre-grade desat + Pre-tonemap Halation + Post-LUT"),
            recommended_layers: sv(&["halation", "texture_stack", "film_lut"]),
            moods: sv(&["cinema", "noir", "gritty", "metallic", "dramatic"]),
            description: s(
                "Skips silver bleaching so a B&W silver image remains atop color dyes: desaturated metallic hues and steep shadow contrast.",
            ),
            pitfalls: s(
                "Crushes darks quickly — pair with TonalHeadroom shadow_lift so shadow detail survives.",
            ),
        },
        AnalogProcessEntry {
            id: s("expired_fog"),
            name: s("Expired Emulsion Fog"),
            stage_hint: s("Post-tonemap Headroom + LightLeak + Heavy Grain + Matte LUT"),
            recommended_layers: sv(&[
                "tonal_headroom",
                "texture_stack",
                "light_leak",
                "dust_and_scratches",
                "film_lut",
            ]),
            moods: sv(&["lo-fi", "nostalgic", "expired", "dreamy", "vintage"]),
            description: s(
                "Age-induced base fog lifts shadows into warm/magenta haze while reducing highlight D-max.",
            ),
            pitfalls: s(
                "Keep dust and light-leak opacities tasteful so the subject remains readable.",
            ),
        },
        AnalogProcessEntry {
            id: s("promist_halation"),
            name: s("Black Pro-Mist + Backing Halation"),
            stage_hint: s("Pre-tonemap Linear HDR"),
            recommended_layers: sv(&["halation", "bloom"]),
            moods: sv(&["cinematic", "ethereal", "nocturnal", "neon", "dreamy"]),
            description: s(
                "True scene-linear HDR scatter before tonemapping: red/orange backing halation around bright bulbs plus gentle mist bloom.",
            ),
            pitfalls: s(
                "Requires scene-linear threshold >= 0.85 so diffuse midtones do not turn muddy.",
            ),
        },
        AnalogProcessEntry {
            id: s("wet_plate_collodion"),
            name: s("Wet Plate Collodion"),
            stage_hint: s("Pre-tonemap LensBlur + Post-tonemap B&W + Scratched Print"),
            recommended_layers: sv(&[
                "lens_blur",
                "texture_stack",
                "dust_and_scratches",
                "border_frame",
            ]),
            moods: sv(&["vintage", "dramatic", "bw", "sculptural", "archival"]),
            description: s(
                "Blue-sensitive orthochromatic tonality, Petzval radial edge swirl/blur, and distressed dark-edge plate borders.",
            ),
            pitfalls: s("Keep focus_radius centered on the subject's eyes."),
        },
        AnalogProcessEntry {
            id: s("ortho_green_filter"),
            name: s("Orthochromatic Green-Filter Print"),
            stage_hint: s("Pre-grade B&W Mixer + Baryta PaperBurn"),
            recommended_layers: sv(&["base_substrate", "texture_stack", "film_lut"]),
            moods: sv(&["bw", "classic", "portrait", "botanical"]),
            description: s(
                "Darkens reds and lifts foliage greens for classical darkroom portraits and botanical silver prints.",
            ),
            pitfalls: s("Can over-darken ruddy skin; moderate B&W red slider to -0.25."),
        },
        AnalogProcessEntry {
            id: s("cyanotype_sunprint"),
            name: s("Prussian Blue Cyanotype"),
            stage_hint: s("Post-tonemap GradientMap + Cotton Rag + Deckled Border"),
            recommended_layers: sv(&[
                "tonal_headroom",
                "gradient_map",
                "texture_stack",
                "border_frame",
            ]),
            moods: sv(&["alternative", "art", "blue", "botanical", "tactile"]),
            description: s(
                "19th-century iron-salt UV contact print yielding deep Prussian blue shadows and hand-coated cotton paper whites.",
            ),
            pitfalls: s(
                "Use matte_white_cap or cotton paper tint so highlights look like uncoated paper, not neon white.",
            ),
        },
        AnalogProcessEntry {
            id: s("risograph_2ink"),
            name: s("2-Ink Risograph Duotone"),
            stage_hint: s("Post-tonemap GradientMap + Halftone + Mottled Paper"),
            recommended_layers: sv(&["gradient_map", "halftone", "texture_stack", "border_frame"]),
            moods: sv(&["graphic", "zine", "print", "bold", "editorial"]),
            description: s(
                "Soy-ink stencil press look combining two vivid ink channels, rotated dot screening, and uncoated pulp texture.",
            ),
            pitfalls: s(
                "Keep halftone frequency >= 80 for portraits so facial features stay legible.",
            ),
        },
        AnalogProcessEntry {
            id: s("xerox_zine"),
            name: s("Xerox Photocopier Zine"),
            stage_hint: s("Post-tonemap Headroom + Xerox Reticulation + Halftone + Crushed LUT"),
            recommended_layers: sv(&["tonal_headroom", "texture_stack", "halftone", "film_lut"]),
            moods: sv(&["zine", "punk", "gritty", "bw", "graphic"]),
            description: s(
                "High-contrast toner crunch with crisp reticulation grit and visible offset screen dots.",
            ),
            pitfalls: s(
                "Use TonalHeadroom first so solid black garments still carry toner texture.",
            ),
        },
        AnalogProcessEntry {
            id: s("sun_bleached_high_key"),
            name: s("Sun-Bleached High-Key"),
            stage_hint: s("Pre-tonemap Bloom + Soft Cotton Paper + Lifted Matte LUT"),
            recommended_layers: sv(&["bloom", "tonal_headroom", "base_substrate", "film_lut"]),
            moods: sv(&["airy", "summer", "pastel", "warm", "dreamy"]),
            description: s(
                "Luminous airy highlights with warm paper bloom, gentle shadow lift, and reduced black density.",
            ),
            pitfalls: s(
                "Guard highlight_clip_pct; apply TonalHeadroom highlight_pull if highlights already clip.",
            ),
        },
    ];

    let recipe_rules = vec![
        CoupledRecipeRule {
            id: s("coupled_texture_lift_lut_toe"),
            title: s("Coupled Texture-Lift + Post-Texture LUT Shadow-Toe"),
            stage_order: s("Stage 4 (TextureStack) -> Stage 5 (FilmLut)"),
            summary: s("Apply FilmLut AFTER TextureStack, never before."),
            mechanism: s(
                "Screen texture passes lift pure blacks into faint shadow fog (0.04..0.14). Running the FilmLut + shadow_toe_crush AFTER textures expands, anchors, and color-tints that shadow fog so grain and paper live inside the film curve.",
            ),
            parameter_guidance: s(
                "Place FilmLut at the end of display layers (before BorderFrame) with shadow_toe_crush 0.03..0.12 and matte_white_cap 0.88..0.97.",
            ),
        },
        CoupledRecipeRule {
            id: s("multi_angle_screen_difference"),
            title: s("Multi-Angle Screen + Cross-Rotated Difference Interference"),
            stage_order: s("Stage 4 (TextureStack::ScreenDiff)"),
            summary: s("Stack 1-3 rotated Screen passes with an orthogonal Difference pass."),
            mechanism: s(
                "Pure Screen only brightens; adding a 90-degree cross-rotated Difference pass with low Special-8 fill_opacity carves micro-dark pits into highlights and midtones, recreating real paper fiber relief.",
            ),
            parameter_guidance: s(
                "Use TextureStackMode::ScreenDiff with pass_count 3, randomize_passes: true, and layer fill_opacity 0.5..0.9.",
            ),
        },
        CoupledRecipeRule {
            id: s("special_eight_fill_vs_opacity"),
            title: s("Adobe Special-8 Fill Opacity vs Linear Opacity"),
            stage_order: s(
                "Any ColorBurn / LinearBurn / ColorDodge / LinearDodge / Difference layer",
            ),
            summary: s("Modulate harsh nonlinear textures with fill_opacity, not just opacity."),
            mechanism: s(
                "In Special-8 modes, fill_opacity scales the texture operand INSIDE the nonlinear formula (e.g. |B - f*S| or 1 - (1-B)/(1 - f*(1-S))), avoiding chalky midtone inversion while preserving full micro-contrast punch.",
            ),
            parameter_guidance: s(
                "Keep opacity 0.75..1.0 and dial fill_opacity 0.18..0.45 on ColorBurn/Difference passes.",
            ),
        },
        CoupledRecipeRule {
            id: s("blend_if_tonal_headroom"),
            title: s("Underlying-Luminance Blend-If Tonal Headroom Guard"),
            stage_order: s("Stage 2 (TonalHeadroom)"),
            summary: s(
                "Lift dead blacks (0..71/255) and pull blown whites (61..255/255) before texturing.",
            ),
            mechanism: s(
                "Textures cannot bite on clipped 0.0 or 1.0 pixels. A Blend-If Screen lift in the bottom 28% and Linear Burn pull in the upper 76% carve tonal headroom for downstream Screen/ColorBurn textures without flattening midtone contrast.",
            ),
            parameter_guidance: s(
                "Insert TonalHeadroom before BaseSubstrate with shadow_lift 0.15..0.30 and highlight_pull 0.10..0.24.",
            ),
        },
        CoupledRecipeRule {
            id: s("midtone_vs_dark_base_routing"),
            title: s("Midtone vs Dark-Base Texture Blend Routing"),
            stage_order: s("Stage 4 (TextureStack)"),
            summary: s(
                "Route DarkBase tiles to ScreenDiff and Midtone/BrightPaper tiles to PaperBurn or SoftWeave.",
            ),
            mechanism: s(
                "Dark-base tiles (mean 20..60/255) add clean luminous grain in Screen without washing out exposure, whereas midtone/bright papers (mean 100..180/255) blow out in Screen and belong in ColorBurn/SoftLight.",
            ),
            parameter_guidance: s(
                "Check TextureLuminanceClass: DarkBase -> ScreenDiff, Midtone/BrightPaper -> PaperBurn/SoftWeave, Neutral50 -> SoftLight.",
            ),
        },
        CoupledRecipeRule {
            id: s("chromatic_substrate_split_toning"),
            title: s("Chromatic Substrate Split-Toning"),
            stage_order: s("Stage 4 (TextureStack tint)"),
            summary: s(
                "Tint texture stacks subtly toward warm paper or cool cyan-teal instead of pure grayscale.",
            ),
            mechanism: s(
                "Real photographic paper bases and film emulsions carry subtle color warmth or cool base density; tinting the texture operand at 10-25% tint_strength integrates texture organically into the color grade.",
            ),
            parameter_guidance: s(
                "Set TextureStack tint to warm cream [1.0, 0.96, 0.90] or cine teal [0.88, 0.97, 0.96] with tint_strength 0.10..0.28.",
            ),
        },
        CoupledRecipeRule {
            id: s("dual_scale_base_foundation"),
            title: s("Dual-Scale Neutral-50% Soft-Light Base Foundation"),
            stage_order: s("Stage 3 (BaseSubstrate)"),
            summary: s(
                "Layer fine neutral-50% organic grain + subtle halftone + orthogonal paper tooth in Soft Light.",
            ),
            mechanism: s(
                "Combining a high-frequency neutral-50% grain tile with a low-frequency orthogonal paper weave provides tactile continuity from 1:1 pixel zoom to full-frame view with zero exposure shift.",
            ),
            parameter_guidance: s(
                "Use BaseSubstrate with base_organic_grain (0.35..0.55), base_halftone_screen (0.08..0.20), paper tooth (0.20..0.35), orthogonal_weave: true.",
            ),
        },
        CoupledRecipeRule {
            id: s("skin_safe_highlight_warmth"),
            title: s("Skin-Safe Highlight Warmth & Texture Protection"),
            stage_order: s("Pre-grade + Creative Masks"),
            summary: s("Protect skin hue/saturation and attenuate coarse grit on portrait frames."),
            mechanism: s(
                "When ImageAnalysis reports skin_tones.coverage_pct > 12%, heavy Xerox grit, high cyan/green casts, or excessive red saturation degrade skin realism.",
            ),
            parameter_guidance: s(
                "Prefer Portra 400 / Pro 400H / HP5+, cap coarse grit opacity <= 0.35, and keep Velvia/Cross-Process intensity <= 0.6.",
            ),
        },
        CoupledRecipeRule {
            id: s("pre_tonemap_optical_energy"),
            title: s("Pre-Tonemap HDR Optical Scatter"),
            stage_order: s("Stage 1 (PreTonemapLinear)"),
            summary: s(
                "Always evaluate Halation and Bloom in scene-referred linear HDR before filmic tonemapping.",
            ),
            mechanism: s(
                "Real specular highlights exceed 1.0 linear; thresholding in HDR linear light ensures only true light sources halo while bright white shirts remain crisp.",
            ),
            parameter_guidance: s(
                "Set Halation/Bloom threshold 0.95..1.4 in scene-linear units with Karis pyramid downsampling.",
            ),
        },
        CoupledRecipeRule {
            id: s("short_edge_resolution_independence"),
            title: s("Short-Edge Resolution Independence"),
            stage_order: s("All spatial & procedural layers"),
            summary: s("Scale grain, textures, and halftone relative to min(width, height)."),
            mechanism: s(
                "Anchoring UV scale to the short edge ensures a Look looks identical between a 1200px preview, a 4K viewport, and a 60MP full-res export.",
            ),
            parameter_guidance: s(
                "Never use raw pixel coordinates for grain/texture frequencies; use normalized short-edge UV scaling.",
            ),
        },
        CoupledRecipeRule {
            id: s("deterministic_per_photo_seed"),
            title: s("Deterministic Per-Photo Variation"),
            stage_order: s("Look application & batch processing"),
            summary: s(
                "Vary grain, dust, and texture rotation per photo via deterministic hashing.",
            ),
            mechanism: s(
                "Using SeedPolicy::PerPhotoDeterministic prevents identical dust specks or paper creases from repeating identically across a batch contact sheet while remaining 100% reproducible on re-export.",
            ),
            parameter_guidance: s(
                "Use PerPhotoDeterministic { salt } on batch-ready Looks; use Locked(seed) only when exact pixel identity across frames is desired.",
            ),
        },
        CoupledRecipeRule {
            id: s("matte_paper_white_cap"),
            title: s("Matte Paper White Cap (D-min)"),
            stage_order: s("Stage 5 (FilmLut)"),
            summary: s("Cap peak display white at 0.90..0.97 to evoke physical reflective paper."),
            mechanism: s(
                "Emissive monitors hit 1.0 pure white, whereas physical cotton and baryta prints reflect slightly less than specular monitor white. Capping matte_white_cap immediately signals a printed photograph.",
            ),
            parameter_guidance: s(
                "Set FilmLut matte_white_cap 0.92..0.96 for editorial prints, 0.85..0.91 for vintage/zine prints.",
            ),
        },
        CoupledRecipeRule {
            id: s("anti_banding_post_lut_dither"),
            title: s("Triangular Dither After Post-Texture LUT"),
            stage_order: s("Stage 5 (FilmLut)"),
            summary: s("Apply 0.003..0.006 triangular dither after matte toe compression."),
            mechanism: s(
                "Compressing shadows into a matte lift narrows the 8-bit quantization range in dark gradients; subtle integer-hashed triangular dither eliminates JPEG/sRGB contour banding.",
            ),
            parameter_guidance: s("Keep FilmLut dither at 0.004 by default."),
        },
        CoupledRecipeRule {
            id: s("border_frame_always_last"),
            title: s("Physical BorderFrame Always Evaluates Last"),
            stage_order: s("Final display layer"),
            summary: s(
                "Place BorderFrame after FilmLut and LightLeak so paper margins stay clean.",
            ),
            mechanism: s(
                "Rebates, Polaroid mounts, and deckled paper edges frame the finished print; evaluating them last preserves clean border color and crisp inner window shadow.",
            ),
            parameter_guidance: s("Keep BorderFrame as the final entry in creative_layers."),
        },
        CoupledRecipeRule {
            id: s("non_tiling_physical_artifacts"),
            title: s("Non-Tiling Physical Artifacts (Dust & Light Leaks)"),
            stage_order: s("Stage 4 (Post-tonemap)"),
            summary: s(
                "Generate dust, hairs, scratches, and light leaks from frame-wide SDFs rather than repeating tiles.",
            ),
            mechanism: s(
                "Human eyes instantly detect tiled scratches or repeated dust patterns. Sparse cell-hashed SDFs and frame-space Gaussian leaks remain organic at any aspect ratio.",
            ),
            parameter_guidance: s(
                "Keep dust_density <= 0.40 and hair_density <= 0.20 for natural film scans.",
            ),
        },
    ];

    CreativeKnowledgeBase {
        film_stocks,
        paper_substrates,
        analog_processes,
        recipe_rules,
    }
}

/// Searches the shared Creative Knowledge Base by optional substring `query`, `category`, and `mood`.
pub fn search_knowledge(
    query: Option<&str>,
    category: Option<KnowledgeCategory>,
    mood: Option<&str>,
) -> KnowledgeSearchResult {
    let kb = creative_knowledge_base();
    let q = query
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let m = mood
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let matches_q = |haystack: &str| -> bool {
        match &q {
            None => true,
            Some(needle) => haystack.to_ascii_lowercase().contains(needle),
        }
    };
    let matches_m = |moods: &[String], extra: &str| -> bool {
        match &m {
            None => true,
            Some(needle) => {
                moods
                    .iter()
                    .any(|x| x.to_ascii_lowercase().contains(needle))
                    || extra.to_ascii_lowercase().contains(needle)
            }
        }
    };

    let want_stocks = category.is_none() || category == Some(KnowledgeCategory::FilmStock);
    let want_papers = category.is_none() || category == Some(KnowledgeCategory::PaperSubstrate);
    let want_procs = category.is_none() || category == Some(KnowledgeCategory::AnalogProcess);
    let want_rules = category.is_none() || category == Some(KnowledgeCategory::RecipeRule);

    let film_stocks = if want_stocks {
        kb.film_stocks
            .iter()
            .filter(|f| {
                let blob = format!(
                    "{} {} {} {} {} {} {}",
                    f.id,
                    f.name,
                    f.format,
                    f.palette_signature,
                    f.contrast_character,
                    f.moods.join(" "),
                    f.best_for.join(" ")
                );
                matches_q(&blob) && matches_m(&f.moods, &blob)
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let paper_substrates = if want_papers {
        kb.paper_substrates
            .iter()
            .filter(|p| {
                let blob = format!(
                    "{} {} {} {} {} {}",
                    p.id,
                    p.name,
                    p.primary_texture_id,
                    p.recommended_stack_mode,
                    p.description,
                    p.moods.join(" ")
                );
                matches_q(&blob) && matches_m(&p.moods, &blob)
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let analog_processes = if want_procs {
        kb.analog_processes
            .iter()
            .filter(|p| {
                let blob = format!(
                    "{} {} {} {} {}",
                    p.id,
                    p.name,
                    p.description,
                    p.recommended_layers.join(" "),
                    p.moods.join(" ")
                );
                matches_q(&blob) && matches_m(&p.moods, &blob)
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let recipe_rules = if want_rules {
        kb.recipe_rules
            .iter()
            .filter(|r| {
                let blob = format!(
                    "{} {} {} {} {}",
                    r.id, r.title, r.summary, r.mechanism, r.parameter_guidance
                );
                matches_q(&blob) && matches_m(&[], &blob)
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    KnowledgeSearchResult {
        query: q,
        category,
        mood: m,
        film_stocks,
        paper_substrates,
        analog_processes,
        recipe_rules,
    }
}

/// Recommends tailored Creative Looks, stocks, paper substrates, and safety guardrails
/// based on quantitative [`ImageAnalysis`] metrics (tone key, clipping, skin coverage, chroma).
pub fn suggest_looks_for_analysis(analysis: &ImageAnalysis) -> Vec<LookSuggestion> {
    let key = analysis.tone.key.to_ascii_lowercase();
    let dr = analysis.tone.dynamic_range_stops_p01_p99;
    let hi_clip = analysis.tone.clip_pct.highlight_any;
    let sh_clip = analysis.tone.clip_pct.shadow_all;
    let skin_pct = analysis.color.skin_tones.coverage_pct;
    let sat_mean = analysis.color.saturation_mean_pct;
    let luma_p50 = analysis.tone.luma_srgb_percentiles.p50;

    let mut base_guardrails = Vec::new();
    if skin_pct >= 12.0 {
        base_guardrails.push(format!(
            "Portrait skin detected ({skin_pct:.1}% coverage): avoid heavy Xerox grit or over-saturated red shifts; keep coarse texture opacity <= 0.35."
        ));
    }
    if hi_clip >= 2.0 {
        base_guardrails.push(format!(
            "Highlight clipping present ({hi_clip:.1}%): engage TonalHeadroom highlight_pull >= 0.18 before textures and keep Bloom/Halation threshold >= 1.1."
        ));
    }
    if sh_clip >= 4.0 {
        base_guardrails.push(format!(
            "Shadow clipping present ({sh_clip:.1}%): engage TonalHeadroom shadow_lift >= 0.22 so textures bite in blacks and keep FilmLut shadow_toe_crush <= 0.05."
        ));
    }

    let mut recs = Vec::new();

    // 1. Portrait / warm editorial candidate
    if skin_pct >= 10.0 || key.contains("normal") || key.contains("high") {
        let mut g = base_guardrails.clone();
        if skin_pct >= 10.0 {
            g.push("Portra 400 + Cotton Rag protects warm-peach skin continuity.".to_owned());
        }
        recs.push(LookSuggestion {
            look_id: "portra_400_cotton".to_owned(),
            look_name: "Portra 400 Cotton Print".to_owned(),
            score: if skin_pct >= 12.0 { 0.96 } else { 0.84 },
            suggested_intensity: if skin_pct >= 18.0 { 0.80 } else { 0.90 },
            recommended_stock_id: "portra_400".to_owned(),
            recommended_substrate_id: "cotton_rag_fine_art".to_owned(),
            rationale: format!(
                "Balanced {key} exposure (p50={luma_p50:.2}, skin={skin_pct:.1}%) pairs naturally with warm Portra highlight latitude and matte cotton tooth."
            ),
            suggested_layers: vec![
                "tonal_headroom".to_owned(),
                "base_substrate".to_owned(),
                "texture_stack".to_owned(),
                "film_lut".to_owned(),
            ],
            guardrails: g,
        });
    }

    // 2. Low-key / nocturnal / high HDR headroom candidate -> CineStill 800T Halation
    if key.contains("low") || luma_p50 < 0.36 || analysis.tone.hdr_headroom_pct > 2.0 {
        let mut g = base_guardrails.clone();
        g.push("Keep Halation threshold >= 1.0 in linear space so specular lamps glow without fogging midtones.".to_owned());
        recs.push(LookSuggestion {
            look_id: "cinestill_800t_halation".to_owned(),
            look_name: "CineStill 800T Halation".to_owned(),
            score: if luma_p50 < 0.34 { 0.95 } else { 0.78 },
            suggested_intensity: 0.90,
            recommended_stock_id: "cinestill_800t".to_owned(),
            recommended_substrate_id: "high_iso_negative_base".to_owned(),
            rationale: format!(
                "Darker {key} tonal balance (p50={luma_p50:.2}, HDR headroom={:.1}%) showcases pre-tonemap red/amber halation and high-ISO tungsten grain.",
                analysis.tone.hdr_headroom_pct
            ),
            suggested_layers: vec![
                "halation".to_owned(),
                "bloom".to_owned(),
                "texture_stack".to_owned(),
                "film_lut".to_owned(),
            ],
            guardrails: g,
        });
    }

    // 3. High-key / airy pastel candidate -> Pro-Mist Pastel
    if key.contains("high") || luma_p50 > 0.62 {
        recs.push(LookSuggestion {
            look_id: "dreamy_promist_pastel".to_owned(),
            look_name: "Pro-Mist Pastel Astia".to_owned(),
            score: 0.92,
            suggested_intensity: 0.85,
            recommended_stock_id: "pro_400h".to_owned(),
            recommended_substrate_id: "cotton_rag_fine_art".to_owned(),
            rationale: format!(
                "Bright {key} frame (p50={luma_p50:.2}) shines with Pro-Mist optical highlight diffusion and airy pastel cotton substrate."
            ),
            suggested_layers: vec![
                "bloom".to_owned(),
                "lens_blur".to_owned(),
                "base_substrate".to_owned(),
                "film_lut".to_owned(),
            ],
            guardrails: base_guardrails.clone(),
        });
    }

    // 4. High dynamic range / strong structure -> Silver-Gelatin Baryta B&W
    if dr >= 6.5 || sat_mean < 22.0 {
        recs.push(LookSuggestion {
            look_id: "ilford_hp5_baryta".to_owned(),
            look_name: "HP5+ Silver Baryta".to_owned(),
            score: if sat_mean < 18.0 { 0.93 } else { 0.82 },
            suggested_intensity: 0.95,
            recommended_stock_id: "hp5_plus_400".to_owned(),
            recommended_substrate_id: "silver_gelatin_baryta".to_owned(),
            rationale: format!(
                "Wide tonal range ({dr:.1} stops, mean sat {sat_mean:.1}%) translates into rich silver-gelatin separation on baryta paper."
            ),
            suggested_layers: vec![
                "tonal_headroom".to_owned(),
                "base_substrate".to_owned(),
                "texture_stack".to_owned(),
                "film_lut".to_owned(),
            ],
            guardrails: base_guardrails.clone(),
        });
    }

    // 5. Vivid landscape / low skin coverage -> Velvia 50 Slide Chrome
    if skin_pct < 8.0 && sat_mean >= 24.0 {
        recs.push(LookSuggestion {
            look_id: "velvia_50_slide_chrome".to_owned(),
            look_name: "Velvia 50 Slide Chrome".to_owned(),
            score: 0.88,
            suggested_intensity: 0.85,
            recommended_stock_id: "velvia_50".to_owned(),
            recommended_substrate_id: "velvet_matte_haze".to_owned(),
            rationale: format!(
                "Colorful non-portrait scene (sat={sat_mean:.1}%, skin={skin_pct:.1}%) handles Velvia slide punch and velvet matte micro-grain cleanly."
            ),
            suggested_layers: vec![
                "chromatic_dispersion".to_owned(),
                "texture_stack".to_owned(),
                "film_lut".to_owned(),
                "border_frame".to_owned(),
            ],
            guardrails: base_guardrails.clone(),
        });
    }

    // Always ensure at least 3 versatile options by adding Classic Chrome Editorial if needed.
    if recs.len() < 3 {
        recs.push(LookSuggestion {
            look_id: "classic_chrome_editorial".to_owned(),
            look_name: "Classic Chrome Laid Print".to_owned(),
            score: 0.80,
            suggested_intensity: 0.85,
            recommended_stock_id: "kodachrome_64".to_owned(),
            recommended_substrate_id: "archival_laid_roller".to_owned(),
            rationale: "Versatile documentary film response with restrained slate blues and tactile laid-paper weave.".to_owned(),
            suggested_layers: vec![
                "tonal_headroom".to_owned(),
                "texture_stack".to_owned(),
                "analog_grain".to_owned(),
                "film_lut".to_owned(),
            ],
            guardrails: base_guardrails,
        });
    }

    recs.sort_by(|a, b| b.score.total_cmp(&a.score));
    recs.truncate(4);
    recs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DevelopRecipe;
    use crate::analysis::analyze_linear_proxy;

    #[test]
    fn knowledge_base_has_expected_breadth_and_valid_texture_refs() {
        let kb = creative_knowledge_base();
        assert_eq!(kb.film_stocks.len(), 20);
        assert_eq!(kb.paper_substrates.len(), 12);
        assert_eq!(kb.analog_processes.len(), 12);
        assert_eq!(kb.recipe_rules.len(), 15);

        for stock in &kb.film_stocks {
            assert!(
                crate::textures::is_valid_texture_id(&stock.recommended_texture_id),
                "stock '{}' references invalid texture '{}'",
                stock.id,
                stock.recommended_texture_id
            );
            assert!(
                crate::is_valid_camera_profile_id(&stock.base_profile_id),
                "stock '{}' references invalid profile '{}'",
                stock.id,
                stock.base_profile_id
            );
        }
        for sub in &kb.paper_substrates {
            assert!(crate::textures::is_valid_texture_id(
                &sub.primary_texture_id
            ));
            if let Some(ref sec) = sub.secondary_texture_id {
                assert!(crate::textures::is_valid_texture_id(sec));
            }
        }
    }

    #[test]
    fn search_knowledge_filters_by_query_category_and_mood() {
        let res = search_knowledge(Some("halation"), None, None);
        assert!(res.total_hits() >= 2);
        assert!(
            res.analog_processes
                .iter()
                .any(|p| p.id == "promist_halation")
        );

        let stocks_only = search_knowledge(None, Some(KnowledgeCategory::FilmStock), Some("neon"));
        assert!(
            stocks_only
                .film_stocks
                .iter()
                .any(|f| f.id == "cinestill_800t")
        );
        assert!(stocks_only.paper_substrates.is_empty());
        assert!(stocks_only.recipe_rules.is_empty());

        let rules = search_knowledge(Some("special-8"), Some(KnowledgeCategory::RecipeRule), None);
        assert!(
            rules
                .recipe_rules
                .iter()
                .any(|r| r.id == "special_eight_fill_vs_opacity")
        );
    }

    #[test]
    fn suggest_looks_for_analysis_returns_tailored_recommendations() {
        // Low-key scene with a bright highlight specular
        let mut proxy = vec![[0.04_f32, 0.05, 0.07]; 200];
        proxy.extend_from_slice(&[[2.5_f32, 1.8, 0.9]; 12]);
        let analysis = analyze_linear_proxy(&proxy, &DevelopRecipe::default(), None);
        let suggestions = suggest_looks_for_analysis(&analysis);
        assert!(!suggestions.is_empty());
        assert!(
            suggestions
                .iter()
                .any(|s| s.look_id == "cinestill_800t_halation")
        );
    }
}
