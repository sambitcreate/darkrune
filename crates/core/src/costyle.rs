//! Capture One `.costyle` / `.costylepack` import into regular Darkrune User Styles.
//!
//! A `.costyle` is a tiny XML document:
//!
//! ```xml
//! <?xml version="1.0"?>
//! <SL Engine="1300">
//!   <E K="Name" V="Warm Matte" />
//!   <E K="Exposure" V="0.33" />
//!   <E K="GradationCurve" V="0,0.06;0.5,0.52;1,0.94" />
//! </SL>
//! ```
//!
//! and a `.costylepack` is a ZIP archive of `.costyle` files. Both are treated as **untrusted**:
//!
//! * The XML tokenizer is hand-written and bounded (byte, element, depth, and attribute caps). It
//!   never processes DTDs: any `<!DOCTYPE`, `<!ENTITY`, `<![CDATA[` or other `<!` markup is
//!   rejected outright, and only the five predefined XML entities plus numeric character
//!   references are decoded, so entity-expansion ("billion laughs") and XXE attacks are impossible.
//! * The ZIP reader never writes to disk (no zip-slip surface), only accepts `stored`/`deflate`
//!   entries, rejects encrypted and Zip64 archives, caps entry count, per-entry and total
//!   uncompressed size *before* inflating, inflates with a hard output limit (zip-bomb proof),
//!   and verifies every entry's CRC-32.
//!
//! Every `<E K=… V=…/>` key ends up in exactly one bucket of the [`CostyleImportReport`]:
//! `mapped` (converted into the recipe), `ignored` (metadata or intentionally dropped geometry),
//! `unsupported` (a known Capture One tool with no faithful Darkrune mapping) or `unknown`.
//! Nothing is dropped silently.
//!
//! ## Value-scale conversions (Capture One → Darkrune)
//!
//! | Capture One key | C1 range | Darkrune field | Conversion |
//! |---|---|---|---|
//! | `Exposure` | −4..+4 EV | `exposure` | identity (EV) |
//! | `Contrast` | −50..+50 | `contrast` | `v / 100` |
//! | `Brightness` | −50..+50 | `brightness` | `v / 100` |
//! | `Saturation` | −100..+100 | `saturation` | `v / 100` |
//! | `HighlightRecovery` / `HdrHighlight` | 0..100 (−100..100) | `highlights` | `−v / 100` (positive C1 = recover = darken) |
//! | `ShadowRecovery` / `HdrShadow` | 0..100 (−100..100) | `shadows` | `v / 100` (positive = lift) |
//! | `WhiteRecovery` / `HdrWhite` | −100..100 | `whites` | `−v / 100` (positive = recover) |
//! | `BlackRecovery` / `HdrBlack` | −100..100 | `blacks` | `v / 100` (positive = lift) |
//! | `ClarityAmount` / `Clarity` | −100..+100 | `clarity` | `v / 100` |
//! | `ClarityStructure` / `Structure` | −100..+100 | `structure` | `v / 100` |
//! | `Dehaze` / `DehazeAmount` | −100..+100 (0..100) | `dehaze` | `v / 100` |
//! | `Vignetting` / `VignettingAmount` | −4..+4 EV | `vignette` | `v / 4` |
//! | `FilmGrainAmount` | 0..100 | `grain` | `v / 100` |
//! | `FilmGrainGranularity` | 0..100 | `grain_size` | `v / 100` |
//! | `UsmAmount` / `SharpeningAmount` | 0..1000 | `sharpen` | `v / 1000` |
//! | `UsmRadius` / `SharpeningRadius` | 0.2..2.5 px | `sharpen_radius` | identity (px, clamped to `0.5..=4`) |
//! | `UsmThreshold` / `SharpeningThreshold` | 0..10 | `sharpen_threshold` | `v / 10` |
//! | `UsmHaloSuppression` / `SharpeningHaloSuppression` | 0..100 | `sharpen_halo` | `v / 100` |
//! | `NoiseReductionLuminance` | 0..100 | `noise_reduction` | `v / 100` |
//! | `NoiseReductionColor` | 0..100 | `nr_color` | `v / 100` |
//! | `ColorBalance{Shadow,Midtone,Highlight}`, `ColorBalance` | `r;g;b` linear gains (neutral `1;1;1`) | `{shadows,midtones,highlights,master}_wheel` | exact inverse of Darkrune's wheel gain model `gain = 2^(0.65·tint + 0.75·luma)`: per-channel `log2(gain)` is projected onto the wheel's red/green/blue chroma axes (`hue_x = (lr − (lg+lb)/2)/(1.5·0.65)`, `hue_y = (lg − lb)/(√3·0.65)`) and the mean onto `luma = mean/0.75` |
//! | `GradationCurve`, `GradationCurve{Red,Green,Blue}`, `GradationCurveY`/`GradationCurveLuma` | `x,y;x,y;…` in `0..1` (or `0..255`) | `curves.{rgb,red,green,blue,luma}` | identity (auto-detects 0..255 and divides by 255); points are also accepted as `x/y` |
//! | `LevelsShadow` / `LevelsHighlight` / `LevelsMidtone` (optionally `…Rgb`) | `0..255` (`r;g;b` or single value) | `levels.in_black` / `in_white` / `in_mid` | `v / 255` for black/white; midtone gamma `g` → `in_mid = clamp(log2(g), −1, 1)`; a triplet is applied per channel |
//! | `LevelsTargetShadow` / `LevelsTargetHighlight` | `0..255` | `levels.out_black` / `out_white` | `v / 255` |
//!
//! Absolute Kelvin white balance (`WhiteBalance*`, `ColorTemperature`, `Tint`), ICC/film-curve
//! references, the Color Editor (`ColorCorrections`), keystone/lens data and style layers are
//! reported as `unsupported`. `Rotation`, `Flip`, `Crop*` and `Orientation` are reported as
//! `ignored` because Darkrune Styles never carry geometry by default.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{
    ColorWheel, CoreError, DevelopRecipe,
    styles::{UserStyle, sanitize_style_slug, save_user_style_in_dir},
};

/// Maximum size of a single `.costyle` document (`1 MiB`).
pub const MAX_COSTYLE_BYTES: usize = 1024 * 1024;
/// Maximum size of a `.costylepack` archive on disk (`32 MiB`).
pub const MAX_COSTYLEPACK_BYTES: usize = 32 * 1024 * 1024;
/// Maximum number of ZIP entries scanned in a `.costylepack`.
pub const MAX_PACK_ENTRIES: usize = 512;
/// Maximum total uncompressed bytes inflated from one `.costylepack` (`64 MiB`).
pub const MAX_PACK_TOTAL_UNCOMPRESSED: usize = 64 * 1024 * 1024;
/// Maximum number of XML elements in a `.costyle`.
pub const MAX_XML_ELEMENTS: usize = 8192;
/// Maximum element nesting depth in a `.costyle`.
pub const MAX_XML_DEPTH: usize = 32;
/// Maximum length of one attribute value (`64 KiB`).
pub const MAX_ATTR_VALUE_BYTES: usize = 64 * 1024;
/// Maximum curve control points accepted per channel.
pub const MAX_CURVE_POINTS: usize = 64;

/// One converted Capture One key.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CostyleMappedKey {
    pub key: String,
    pub value: String,
    /// Darkrune target field (dot path), e.g. `contrast` or `curves.rgb`.
    pub target: String,
    /// Human readable converted value.
    pub converted: String,
}

/// A recognised-but-not-applied key with the reason.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CostyleKeyNote {
    pub key: String,
    pub value: String,
    pub reason: String,
}

/// Exhaustive per-key report of one `.costyle` import.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CostyleImportReport {
    /// File name (or pack entry name) the style came from.
    pub source: String,
    /// `SL Engine` attribute (Capture One processing engine version) when present.
    pub engine: Option<String>,
    pub style_name: String,
    pub mapped: Vec<CostyleMappedKey>,
    pub ignored: Vec<CostyleKeyNote>,
    pub unsupported: Vec<CostyleKeyNote>,
    /// Keys Darkrune does not recognise at all.
    pub unknown: Vec<CostyleKeyNote>,
    pub warnings: Vec<String>,
}

/// One parsed + converted Capture One style.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImportedCostyle {
    pub style: UserStyle,
    pub report: CostyleImportReport,
}

/// Result of persisting one imported style into the User Styles directory.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CostyleSaveOutcome {
    pub name: String,
    pub slug: String,
    /// Saved JSON path (`None` when skipped).
    pub path: Option<PathBuf>,
    /// Why the style was not saved (e.g. an existing style with the same slug and `overwrite: false`).
    pub skipped: Option<String>,
    pub report: CostyleImportReport,
}

// ---------------------------------------------------------------------------------------------
// Bounded XML tokenizer
// ---------------------------------------------------------------------------------------------

/// Parsed `.costyle` document: root engine attribute + top-level `E` key/value pairs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CostyleDocument {
    pub engine: Option<String>,
    pub entries: Vec<(String, String)>,
    /// Number of `E` elements found nested below the root (e.g. style layers) that were skipped.
    pub nested_entries_skipped: usize,
}

fn xml_err(msg: impl Into<String>) -> CoreError {
    CoreError::Validation(format!("Invalid .costyle XML: {}", msg.into()))
}

fn decode_entities(raw: &str) -> Result<String, CoreError> {
    if !raw.contains('&') {
        return Ok(raw.to_owned());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let end = after
            .find(';')
            .filter(|&e| e <= 10)
            .ok_or_else(|| xml_err("unterminated entity reference"))?;
        let name = &after[..end];
        let ch = match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = name.strip_prefix("#x").or(name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse::<u32>().ok()
                } else {
                    return Err(xml_err(format!(
                        "entity '&{name};' is not allowed (DTD entities are never expanded)"
                    )));
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| xml_err(format!("invalid character reference '&{name};'")))?
            }
        };
        out.push(ch);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')
}

/// Parses a `.costyle` XML document with strict caps and zero DTD processing.
pub fn parse_costyle_xml(bytes: &[u8]) -> Result<CostyleDocument, CoreError> {
    if bytes.len() > MAX_COSTYLE_BYTES {
        return Err(xml_err(format!(
            "document is {} bytes (limit {MAX_COSTYLE_BYTES})",
            bytes.len()
        )));
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| xml_err("document is not UTF-8"))?;

    let mut doc = CostyleDocument::default();
    let mut stack: Vec<String> = Vec::new();
    let mut root_seen = false;
    let mut elements = 0usize;
    let mut i = 0usize;
    let b = text.as_bytes();

    while i < b.len() {
        if b[i] != b'<' {
            // Character data: only whitespace is meaningful-free; tolerate stray text inside root.
            if stack.is_empty() && !b[i].is_ascii_whitespace() {
                return Err(xml_err("text outside the root element"));
            }
            i += 1;
            continue;
        }
        let tail = &text[i..];
        if tail.starts_with("<?") {
            let end = tail
                .find("?>")
                .ok_or_else(|| xml_err("unterminated <? ?>"))?;
            i += end + 2;
            continue;
        }
        if let Some(comment) = tail.strip_prefix("<!--") {
            let end = comment
                .find("-->")
                .ok_or_else(|| xml_err("unterminated comment"))?;
            i += 4 + end + 3;
            continue;
        }
        if tail.starts_with("<!") {
            return Err(xml_err(
                "DOCTYPE / ENTITY / CDATA declarations are rejected for security",
            ));
        }
        if let Some(close) = tail.strip_prefix("</") {
            let end = close
                .find('>')
                .ok_or_else(|| xml_err("unterminated end tag"))?;
            let name = close[..end].trim();
            match stack.pop() {
                Some(open) if open == name => {}
                _ => return Err(xml_err(format!("mismatched end tag </{name}>"))),
            }
            i += 2 + end + 1;
            continue;
        }

        // Start tag.
        elements += 1;
        if elements > MAX_XML_ELEMENTS {
            return Err(xml_err(format!("more than {MAX_XML_ELEMENTS} elements")));
        }
        let mut j = i + 1;
        let name_start = j;
        while j < b.len() && is_name_char(b[j] as char) {
            j += 1;
        }
        if j == name_start {
            return Err(xml_err("malformed start tag"));
        }
        let name = text[name_start..j].to_owned();
        let mut attrs: Vec<(String, String)> = Vec::new();
        let self_closing;
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() {
                return Err(xml_err("unterminated start tag"));
            }
            if b[j] == b'/' {
                if b.get(j + 1) != Some(&b'>') {
                    return Err(xml_err("malformed self-closing tag"));
                }
                self_closing = true;
                j += 2;
                break;
            }
            if b[j] == b'>' {
                self_closing = false;
                j += 1;
                break;
            }
            let an_start = j;
            while j < b.len() && is_name_char(b[j] as char) {
                j += 1;
            }
            if j == an_start {
                return Err(xml_err(format!("malformed attribute in <{name}>")));
            }
            let attr_name = text[an_start..j].to_owned();
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if b.get(j) != Some(&b'=') {
                return Err(xml_err(format!("attribute '{attr_name}' missing '='")));
            }
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let quote = *b.get(j).ok_or_else(|| xml_err("unterminated attribute"))?;
            if quote != b'"' && quote != b'\'' {
                return Err(xml_err(format!("attribute '{attr_name}' must be quoted")));
            }
            j += 1;
            let v_start = j;
            while j < b.len() && b[j] != quote {
                if b[j] == b'<' {
                    return Err(xml_err("'<' inside attribute value"));
                }
                j += 1;
            }
            if j >= b.len() {
                return Err(xml_err("unterminated attribute value"));
            }
            if j - v_start > MAX_ATTR_VALUE_BYTES {
                return Err(xml_err(format!(
                    "attribute value longer than {MAX_ATTR_VALUE_BYTES} bytes"
                )));
            }
            let value = decode_entities(&text[v_start..j])?;
            j += 1;
            if attrs.iter().any(|(n, _)| *n == attr_name) {
                return Err(xml_err(format!("duplicate attribute '{attr_name}'")));
            }
            attrs.push((attr_name, value));
        }

        if stack.is_empty() {
            if root_seen {
                return Err(xml_err("multiple root elements"));
            }
            root_seen = true;
            if name != "SL" {
                return Err(xml_err(format!(
                    "root element is <{name}>, expected Capture One <SL>"
                )));
            }
            doc.engine = attrs
                .iter()
                .find(|(n, _)| n == "Engine")
                .map(|(_, v)| v.clone());
        } else if name == "E" {
            let k = attrs.iter().find(|(n, _)| n == "K").map(|(_, v)| v.clone());
            let v = attrs.iter().find(|(n, _)| n == "V").map(|(_, v)| v.clone());
            if stack.len() == 1 {
                if let Some(k) = k {
                    doc.entries.push((k, v.unwrap_or_default()));
                }
            } else {
                doc.nested_entries_skipped += 1;
            }
        }

        if !self_closing {
            stack.push(name);
            if stack.len() > MAX_XML_DEPTH {
                return Err(xml_err(format!("nesting deeper than {MAX_XML_DEPTH}")));
            }
        }
        i = j;
    }
    if !stack.is_empty() {
        return Err(xml_err(format!(
            "unclosed element <{}>",
            stack[stack.len() - 1]
        )));
    }
    if !root_seen {
        return Err(xml_err("no <SL> root element"));
    }
    Ok(doc)
}

// ---------------------------------------------------------------------------------------------
// Key mapping
// ---------------------------------------------------------------------------------------------

fn parse_num(raw: &str) -> Option<f32> {
    let t = raw.trim();
    let v = t
        .parse::<f32>()
        .ok()
        .or_else(|| t.replace(',', ".").parse::<f32>().ok())?;
    v.is_finite().then_some(v)
}

fn parse_triplet(raw: &str) -> Option<[f32; 3]> {
    let parts: Vec<f32> = raw
        .split([';', ' ', '\t'])
        .filter(|s| !s.trim().is_empty())
        .map(parse_num)
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [r, g, b] | [r, g, b, _] => Some([*r, *g, *b]),
        _ => None,
    }
}

/// Parses a Capture One gradation curve string into sorted `[x, y]` points in `0..=1`.
pub fn parse_costyle_curve(raw: &str) -> Result<Vec<[f32; 2]>, String> {
    let mut nums: Vec<f32> = Vec::new();
    let point_strs: Vec<&str> = if raw.contains(';') {
        raw.split(';').filter(|s| !s.trim().is_empty()).collect()
    } else {
        vec![raw]
    };
    for p in point_strs {
        for n in p
            .split([',', '/', ' ', '\t', '\n', '\r'])
            .filter(|s| !s.trim().is_empty())
        {
            nums.push(parse_num(n).ok_or_else(|| format!("non-numeric curve value '{n}'"))?);
            if nums.len() > MAX_CURVE_POINTS * 2 {
                return Err(format!("more than {MAX_CURVE_POINTS} curve points"));
            }
        }
    }
    if nums.len() < 4 || !nums.len().is_multiple_of(2) {
        return Err("curve needs an even number of coordinates and at least 2 points".to_owned());
    }
    let scale = if nums.iter().any(|v| *v > 1.0 + 1e-4) {
        1.0 / 255.0
    } else {
        1.0
    };
    let mut pts: Vec<[f32; 2]> = nums
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            [
                (c[0] * scale).clamp(0.0, 1.0),
                (c[1] * scale).clamp(0.0, 1.0),
            ]
        })
        .collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-5);
    if pts.len() < 2 {
        return Err("curve collapses to fewer than 2 distinct points".to_owned());
    }
    Ok(pts)
}

/// Converts Capture One linear RGB balance gains into a Darkrune [`ColorWheel`] by inverting
/// Darkrune's `gain = 2^(0.65·tint + 0.75·luma)` wheel model.
pub fn rgb_gains_to_wheel(gains: [f32; 3]) -> ColorWheel {
    let l = gains.map(|g| g.max(1e-4).log2());
    let hue_x = (l[0] - 0.5 * (l[1] + l[2])) / (1.5 * 0.65);
    let hue_y = (l[1] - l[2]) / (2.0 * 0.866_025_4 * 0.65);
    let luma = ((l[0] + l[1] + l[2]) / 3.0) / 0.75;
    ColorWheel::new(hue_x, hue_y, luma).clamped()
}

enum KeyClass {
    Mapped {
        target: String,
        converted: String,
        group: &'static str,
    },
    Ignored(&'static str),
    Unsupported(&'static str),
    Unknown,
    Invalid(String),
}

fn set_scalar(
    field: &mut f32,
    v: f32,
    min: f32,
    max: f32,
    target: &str,
    group: &'static str,
) -> KeyClass {
    let c = v.clamp(min, max);
    *field = c;
    KeyClass::Mapped {
        target: target.to_owned(),
        converted: format!("{c:.4}"),
        group,
    }
}

fn levels_value(raw: &str) -> Option<[f32; 3]> {
    parse_triplet(raw).or_else(|| parse_num(raw).map(|v| [v, v, v]))
}

fn classify(key: &str, value: &str, r: &mut DevelopRecipe) -> KeyClass {
    let num = || parse_num(value);
    macro_rules! scalar {
        ($field:expr, $conv:expr, $min:expr, $max:expr, $target:expr, $group:expr) => {
            match num() {
                Some(v) => set_scalar(&mut $field, $conv(v), $min, $max, $target, $group),
                None => KeyClass::Invalid(format!("expected a number, got '{value}'")),
            }
        };
    }
    match key {
        // Metadata.
        "Name" | "UUID" | "StyleSource" | "Description" | "Author" | "Version" | "Engine"
        | "StyleCategory" | "Created" | "Modified" => KeyClass::Ignored("style metadata"),
        "Rotation" | "Flip" | "FlipHorizontal" | "FlipVertical" | "Orientation" | "Crop"
        | "CropRect" | "CropAspect" | "Straighten" => {
            KeyClass::Ignored("geometry is intentionally not imported into Styles")
        }

        // Exposure / HDR.
        "Exposure" => scalar!(r.exposure, |v| v, -5.0, 5.0, "exposure", "tone"),
        "Contrast" => scalar!(r.contrast, |v| v / 100.0, -1.0, 1.0, "contrast", "tone"),
        "Brightness" => scalar!(r.brightness, |v| v / 100.0, -1.0, 1.0, "brightness", "tone"),
        "Saturation" => scalar!(
            r.saturation,
            |v| v / 100.0,
            -1.0,
            1.0,
            "saturation",
            "color"
        ),
        "HighlightRecovery" | "HdrHighlight" | "HDRHighlight" => {
            scalar!(
                r.highlights,
                |v: f32| -v / 100.0,
                -1.0,
                1.0,
                "highlights",
                "tone"
            )
        }
        "ShadowRecovery" | "HdrShadow" | "HDRShadow" => {
            scalar!(r.shadows, |v| v / 100.0, -1.0, 1.0, "shadows", "tone")
        }
        "WhiteRecovery" | "HdrWhite" | "HDRWhite" => {
            scalar!(r.whites, |v: f32| -v / 100.0, -1.0, 1.0, "whites", "tone")
        }
        "BlackRecovery" | "HdrBlack" | "HDRBlack" => {
            scalar!(r.blacks, |v| v / 100.0, -1.0, 1.0, "blacks", "tone")
        }

        // Detail.
        "ClarityAmount" | "Clarity" => {
            scalar!(r.clarity, |v| v / 100.0, -1.0, 1.0, "clarity", "detail")
        }
        "ClarityStructure" | "Structure" => {
            scalar!(r.structure, |v| v / 100.0, -1.0, 1.0, "structure", "detail")
        }
        "Dehaze" | "DehazeAmount" => {
            scalar!(r.dehaze, |v| v / 100.0, -1.0, 1.0, "dehaze", "detail")
        }
        "UsmAmount" | "SharpeningAmount" | "Sharpening" => {
            scalar!(r.sharpen, |v| v / 1000.0, 0.0, 1.0, "sharpen", "detail")
        }
        "UsmRadius" | "SharpeningRadius" => {
            scalar!(
                r.sharpen_radius,
                |v| v,
                0.5,
                4.0,
                "sharpen_radius",
                "detail"
            )
        }
        "UsmThreshold" | "SharpeningThreshold" => scalar!(
            r.sharpen_threshold,
            |v| v / 10.0,
            0.0,
            1.0,
            "sharpen_threshold",
            "detail"
        ),
        "UsmHaloSuppression" | "SharpeningHaloSuppression" => scalar!(
            r.sharpen_halo,
            |v| v / 100.0,
            0.0,
            1.0,
            "sharpen_halo",
            "detail"
        ),
        "NoiseReductionLuminance" | "NoiseReduction" => scalar!(
            r.noise_reduction,
            |v| v / 100.0,
            0.0,
            1.0,
            "noise_reduction",
            "detail"
        ),
        "NoiseReductionColor" => {
            scalar!(r.nr_color, |v| v / 100.0, 0.0, 1.0, "nr_color", "detail")
        }

        // Effects.
        "Vignetting" | "VignettingAmount" => {
            scalar!(r.vignette, |v| v / 4.0, -1.0, 1.0, "vignette", "effects")
        }
        "FilmGrainAmount" | "GrainAmount" => {
            scalar!(r.grain, |v| v / 100.0, 0.0, 1.0, "grain", "effects")
        }
        "FilmGrainGranularity" | "GrainGranularity" => {
            scalar!(
                r.grain_size,
                |v| v / 100.0,
                0.0,
                1.0,
                "grain_size",
                "effects"
            )
        }

        // Color balance.
        "ColorBalance"
        | "ColorBalanceMaster"
        | "ColorBalanceShadow"
        | "ColorBalanceMidtone"
        | "ColorBalanceHighlight" => {
            let Some(gains) = parse_triplet(value) else {
                return KeyClass::Invalid(format!("expected 'r;g;b' gains, got '{value}'"));
            };
            if gains.iter().any(|g| *g <= 0.0) {
                return KeyClass::Invalid("color balance gains must be positive".to_owned());
            }
            let wheel = rgb_gains_to_wheel(gains);
            let (slot, target) = match key {
                "ColorBalanceShadow" => (&mut r.shadows_wheel, "shadows_wheel"),
                "ColorBalanceMidtone" => (&mut r.midtones_wheel, "midtones_wheel"),
                "ColorBalanceHighlight" => (&mut r.highlights_wheel, "highlights_wheel"),
                _ => (&mut r.master_wheel, "master_wheel"),
            };
            *slot = wheel;
            KeyClass::Mapped {
                target: target.to_owned(),
                converted: format!(
                    "hue_x={:.4} hue_y={:.4} luma={:.4}",
                    wheel.hue_x, wheel.hue_y, wheel.luma
                ),
                group: "wheels",
            }
        }

        // Curves.
        "GradationCurve"
        | "GradationCurveRgb"
        | "GradationCurveRGB"
        | "GradationCurveRed"
        | "GradationCurveGreen"
        | "GradationCurveBlue"
        | "GradationCurveY"
        | "GradationCurveLuma" => match parse_costyle_curve(value) {
            Ok(pts) => {
                let (slot, target) = match key {
                    "GradationCurveRed" => (&mut r.curves.red, "curves.red"),
                    "GradationCurveGreen" => (&mut r.curves.green, "curves.green"),
                    "GradationCurveBlue" => (&mut r.curves.blue, "curves.blue"),
                    "GradationCurveY" | "GradationCurveLuma" => (&mut r.curves.luma, "curves.luma"),
                    _ => (&mut r.curves.rgb, "curves.rgb"),
                };
                let converted = format!("{} point(s)", pts.len());
                *slot = pts;
                KeyClass::Mapped {
                    target: target.to_owned(),
                    converted,
                    group: "curves",
                }
            }
            Err(e) => KeyClass::Invalid(e),
        },

        // Levels.
        "LevelsShadow"
        | "LevelsShadowRgb"
        | "LevelsHighlight"
        | "LevelsHighlightRgb"
        | "LevelsMidtone"
        | "LevelsMidtoneRgb"
        | "LevelsTargetShadow"
        | "LevelsTargetHighlight" => {
            let Some(vals) = levels_value(value) else {
                return KeyClass::Invalid(format!("expected levels value(s), got '{value}'"));
            };
            let base = key.trim_end_matches("Rgb");
            let conv = |v: f32| -> f32 {
                match base {
                    "LevelsMidtone" => {
                        // C1 stores midtone as a gamma multiplier (1.0 neutral).
                        if v > 0.0 {
                            v.log2().clamp(-1.0, 1.0)
                        } else {
                            0.0
                        }
                    }
                    _ => {
                        let n = if v > 1.0 + 1e-4 { v / 255.0 } else { v };
                        n.clamp(0.0, 1.0)
                    }
                }
            };
            let (lo, hi) = match base {
                "LevelsShadow" => (0.0, 0.95),
                "LevelsHighlight" => (0.05, 1.0),
                "LevelsMidtone" => (-1.0, 1.0),
                _ => (0.0, 1.0),
            };
            let c = vals.map(|v| conv(v).clamp(lo, hi));
            let pick = |ch: &mut crate::color_science::ChannelLevels, v: f32| match base {
                "LevelsShadow" => ch.in_black = v,
                "LevelsHighlight" => ch.in_white = v,
                "LevelsMidtone" => ch.in_mid = v,
                "LevelsTargetShadow" => ch.out_black = v,
                _ => ch.out_white = v,
            };
            let field = match base {
                "LevelsShadow" => "in_black",
                "LevelsHighlight" => "in_white",
                "LevelsMidtone" => "in_mid",
                "LevelsTargetShadow" => "out_black",
                _ => "out_white",
            };
            let uniform = (c[0] - c[1]).abs() < 1e-5 && (c[1] - c[2]).abs() < 1e-5;
            if uniform {
                match field {
                    "in_black" => r.levels.in_black = c[0],
                    "in_white" => r.levels.in_white = c[0],
                    "in_mid" => r.levels.in_mid = c[0],
                    "out_black" => r.levels.out_black = c[0],
                    _ => r.levels.out_white = c[0],
                }
            } else {
                pick(&mut r.levels.red, c[0]);
                pick(&mut r.levels.green, c[1]);
                pick(&mut r.levels.blue, c[2]);
            }
            KeyClass::Mapped {
                target: if uniform {
                    format!("levels.{field}")
                } else {
                    format!("levels.{{red,green,blue}}.{field}")
                },
                converted: if uniform {
                    format!("{:.4}", c[0])
                } else {
                    format!("{:.4};{:.4};{:.4}", c[0], c[1], c[2])
                },
                group: "levels",
            }
        }

        // Known Capture One tools with no faithful Darkrune equivalent.
        "WhiteBalance"
        | "WhiteBalanceMode"
        | "ColorTemperature"
        | "Temperature"
        | "Tint"
        | "WhiteBalanceTemperature"
        | "WhiteBalanceTint" => KeyClass::Unsupported(
            "absolute Kelvin white balance cannot map to Darkrune's relative temperature/tint",
        ),
        "ColorCorrections" | "ColorEditor" | "SkinTone" | "ColorEditorAdvanced" => {
            KeyClass::Unsupported("Capture One Color Editor data is not imported")
        }
        "ICCProfile" | "Curve" | "FilmCurve" | "OutputProfile" | "InputProfile" => {
            KeyClass::Unsupported("ICC profile / film curve references are camera specific")
        }
        "Keystone"
        | "LensProfile"
        | "Distortion"
        | "LightFalloff"
        | "ChromaticAberration"
        | "PurpleFringing"
        | "Moire"
        | "Lcc"
        | "LCC" => KeyClass::Unsupported("lens / keystone corrections are lens specific"),
        "ClarityMethod" | "FilmGrainType" | "VignettingMethod" | "SharpeningMethod" => {
            KeyClass::Unsupported("method selectors have no 1:1 Darkrune enum mapping")
        }
        "BlackAndWhite" | "BWEnabled" | "BlackAndWhiteEnabled" => {
            KeyClass::Unsupported("Black & White mixer settings are not imported")
        }
        _ => KeyClass::Unknown,
    }
}

/// Converts a parsed `.costyle` document into a sparse [`UserStyle`] plus a full report.
///
/// `fallback_name` is used when the document has no `Name` key (normally the file stem).
pub fn costyle_document_to_style(
    doc: &CostyleDocument,
    fallback_name: &str,
    source: &str,
) -> Result<ImportedCostyle, CoreError> {
    let mut recipe = DevelopRecipe::default();
    let mut report = CostyleImportReport {
        source: source.to_owned(),
        engine: doc.engine.clone(),
        ..Default::default()
    };
    let mut groups: BTreeSet<&'static str> = BTreeSet::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();

    for (k, v) in &doc.entries {
        let key = k.trim();
        if !seen.insert(key) {
            report
                .warnings
                .push(format!("duplicate key '{key}': last value wins"));
        }
        match classify(key, v, &mut recipe) {
            KeyClass::Mapped {
                target,
                converted,
                group,
            } => {
                groups.insert(group);
                report.mapped.push(CostyleMappedKey {
                    key: key.to_owned(),
                    value: v.clone(),
                    target,
                    converted,
                });
            }
            KeyClass::Ignored(reason) => report.ignored.push(CostyleKeyNote {
                key: key.to_owned(),
                value: v.clone(),
                reason: reason.to_owned(),
            }),
            KeyClass::Unsupported(reason) => report.unsupported.push(CostyleKeyNote {
                key: key.to_owned(),
                value: v.clone(),
                reason: reason.to_owned(),
            }),
            KeyClass::Unknown => report.unknown.push(CostyleKeyNote {
                key: key.to_owned(),
                value: v.clone(),
                reason: "not a recognised Capture One style key".to_owned(),
            }),
            KeyClass::Invalid(reason) => report.unsupported.push(CostyleKeyNote {
                key: key.to_owned(),
                value: v.clone(),
                reason: format!("invalid value: {reason}"),
            }),
        }
    }
    if doc.nested_entries_skipped > 0 {
        report.warnings.push(format!(
            "{} nested entr{} (style layers / local adjustments) skipped",
            doc.nested_entries_skipped,
            if doc.nested_entries_skipped == 1 {
                "y"
            } else {
                "ies"
            }
        ));
    }

    let raw_name = doc
        .entries
        .iter()
        .rev()
        .find(|(k, _)| k == "Name")
        .map(|(_, v)| v.trim().to_owned())
        .filter(|n| sanitize_style_slug(n).is_ok())
        .unwrap_or_else(|| fallback_name.trim().to_owned());
    let name: String = raw_name.chars().take(96).collect();
    sanitize_style_slug(&name).map_err(|_| {
        CoreError::Validation(format!(
            "Could not derive a valid style name from '{name}' ({source})"
        ))
    })?;
    report.style_name = name.clone();

    let group_list: Vec<String> = if groups.is_empty() {
        // An empty group list means "all default groups" to UserStyle::from_recipe; keep the
        // style empty-but-valid by naming a single group.
        vec!["tone".to_owned()]
    } else {
        groups.iter().map(|g| (*g).to_owned()).collect()
    };
    let description = format!(
        "Imported from Capture One style '{source}'{}",
        doc.engine
            .as_deref()
            .map(|e| format!(" (engine {e})"))
            .unwrap_or_default()
    );
    let style = UserStyle::from_recipe(&name, description, &recipe.sanitized(), &group_list)?;
    Ok(ImportedCostyle { style, report })
}

/// Parses `.costyle` bytes and converts them into an [`ImportedCostyle`].
pub fn import_costyle_bytes(
    bytes: &[u8],
    fallback_name: &str,
    source: &str,
) -> Result<ImportedCostyle, CoreError> {
    let doc = parse_costyle_xml(bytes)?;
    costyle_document_to_style(&doc, fallback_name, source)
}

// ---------------------------------------------------------------------------------------------
// Minimal, bounded ZIP reader (.costylepack)
// ---------------------------------------------------------------------------------------------

fn zip_err(msg: impl Into<String>) -> CoreError {
    CoreError::Validation(format!("Invalid .costylepack archive: {}", msg.into()))
}

fn rd_u16(b: &[u8], at: usize) -> Result<u16, CoreError> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| zip_err("truncated header"))
}

fn rd_u32(b: &[u8], at: usize) -> Result<u32, CoreError> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| zip_err("truncated header"))
}

fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *slot = c;
        }
        t
    });
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = table[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// One `.costyle` entry extracted (in memory only) from a `.costylepack`.
#[derive(Clone, Debug, PartialEq)]
pub struct PackEntry {
    pub name: String,
    pub data: Vec<u8>,
}

/// Reads all `.costyle` entries from a `.costylepack` ZIP held in memory.
///
/// Returns the entries plus warnings for skipped entries (non-`.costyle`, unsafe names, etc.).
pub fn read_costylepack(bytes: &[u8]) -> Result<(Vec<PackEntry>, Vec<String>), CoreError> {
    if bytes.len() > MAX_COSTYLEPACK_BYTES {
        return Err(zip_err(format!(
            "archive is {} bytes (limit {MAX_COSTYLEPACK_BYTES})",
            bytes.len()
        )));
    }
    if bytes.len() < 22 {
        return Err(zip_err("too small to be a ZIP archive"));
    }
    // Locate the End Of Central Directory record (max 64 KiB comment).
    let search_start = bytes.len().saturating_sub(22 + 65_535);
    let eocd = (search_start..=bytes.len() - 22)
        .rev()
        .find(|&i| bytes[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(|| zip_err("end of central directory not found"))?;
    let disk = rd_u16(bytes, eocd + 4)?;
    let cd_disk = rd_u16(bytes, eocd + 6)?;
    let total = rd_u16(bytes, eocd + 10)? as usize;
    let cd_size = rd_u32(bytes, eocd + 12)? as usize;
    let cd_off = rd_u32(bytes, eocd + 16)? as usize;
    if disk != 0 || cd_disk != 0 {
        return Err(zip_err("multi-disk archives are not supported"));
    }
    if total == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF {
        return Err(zip_err("Zip64 archives are not supported"));
    }
    if total > MAX_PACK_ENTRIES {
        return Err(zip_err(format!(
            "{total} entries exceeds the {MAX_PACK_ENTRIES}-entry limit"
        )));
    }
    if cd_off.checked_add(cd_size).is_none_or(|end| end > eocd) {
        return Err(zip_err("central directory out of bounds"));
    }

    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut total_uncompressed = 0usize;
    let mut p = cd_off;
    for _ in 0..total {
        if rd_u32(bytes, p)? != 0x0201_4b50 {
            return Err(zip_err("bad central directory signature"));
        }
        let flags = rd_u16(bytes, p + 8)?;
        let method = rd_u16(bytes, p + 10)?;
        let crc = rd_u32(bytes, p + 16)?;
        let comp_size = rd_u32(bytes, p + 20)? as usize;
        let uncomp_size = rd_u32(bytes, p + 24)? as usize;
        let name_len = rd_u16(bytes, p + 28)? as usize;
        let extra_len = rd_u16(bytes, p + 30)? as usize;
        let comment_len = rd_u16(bytes, p + 32)? as usize;
        let local_off = rd_u32(bytes, p + 42)? as usize;
        let name_bytes = bytes
            .get(p + 46..p + 46 + name_len)
            .ok_or_else(|| zip_err("truncated entry name"))?;
        p += 46 + name_len + extra_len + comment_len;

        let name = String::from_utf8_lossy(name_bytes).into_owned();
        let base = name.rsplit('/').next().unwrap_or("");
        if name.ends_with('/') {
            continue; // directory entry
        }
        if name.starts_with('/')
            || name.contains('\\')
            || name.contains('\0')
            || name.split('/').any(|c| c == "..")
            || name.starts_with("__MACOSX/")
            || base.starts_with('.')
        {
            warnings.push(format!("skipped unsafe or hidden entry '{name}'"));
            continue;
        }
        if !base.to_ascii_lowercase().ends_with(".costyle") {
            warnings.push(format!("skipped non-.costyle entry '{name}'"));
            continue;
        }
        if flags & 0x0001 != 0 {
            warnings.push(format!("skipped encrypted entry '{name}'"));
            continue;
        }
        if uncomp_size > MAX_COSTYLE_BYTES {
            warnings.push(format!(
                "skipped '{name}': {uncomp_size} bytes exceeds the {MAX_COSTYLE_BYTES}-byte style limit"
            ));
            continue;
        }
        total_uncompressed += uncomp_size;
        if total_uncompressed > MAX_PACK_TOTAL_UNCOMPRESSED {
            return Err(zip_err(format!(
                "total uncompressed size exceeds {MAX_PACK_TOTAL_UNCOMPRESSED} bytes"
            )));
        }

        if rd_u32(bytes, local_off)? != 0x0403_4b50 {
            return Err(zip_err(format!("bad local header for '{name}'")));
        }
        let l_name = rd_u16(bytes, local_off + 26)? as usize;
        let l_extra = rd_u16(bytes, local_off + 28)? as usize;
        let data_start = local_off + 30 + l_name + l_extra;
        let raw = bytes
            .get(data_start..data_start.saturating_add(comp_size))
            .ok_or_else(|| zip_err(format!("entry '{name}' data out of bounds")))?;
        let data = match method {
            0 => {
                if comp_size != uncomp_size {
                    return Err(zip_err(format!("stored entry '{name}' size mismatch")));
                }
                raw.to_vec()
            }
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, uncomp_size)
                .map_err(|_| zip_err(format!("entry '{name}' failed to inflate within limits")))?,
            other => {
                warnings.push(format!(
                    "skipped '{name}': unsupported compression method {other}"
                ));
                continue;
            }
        };
        if data.len() != uncomp_size {
            return Err(zip_err(format!("entry '{name}' size mismatch")));
        }
        if crc32(&data) != crc {
            return Err(zip_err(format!("entry '{name}' CRC mismatch")));
        }
        out.push(PackEntry { name, data });
    }
    Ok((out, warnings))
}

// ---------------------------------------------------------------------------------------------
// File-level entry points
// ---------------------------------------------------------------------------------------------

/// Returns `true` when `path` has a `.costyle` or `.costylepack` extension.
pub fn is_costyle_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("costyle") || e.eq_ignore_ascii_case("costylepack"))
        .unwrap_or(false)
}

fn read_capped(path: &Path, cap: usize) -> Result<Vec<u8>, CoreError> {
    use std::io::Read;
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(CoreError::Validation(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    if meta.len() > cap as u64 {
        return Err(CoreError::Validation(format!(
            "{} is {} bytes (limit {cap})",
            path.display(),
            meta.len()
        )));
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path)?
        .take(cap as u64 + 1)
        .read_to_end(&mut buf)?;
    if buf.len() > cap {
        return Err(CoreError::Validation(format!(
            "{} grew beyond {cap} bytes while reading",
            path.display()
        )));
    }
    Ok(buf)
}

/// Parses a `.costyle` or `.costylepack` file into converted styles (nothing is written).
///
/// For packs, entries that fail to parse are reported in the returned warnings rather than
/// aborting the whole import.
pub fn import_style_file(path: &Path) -> Result<(Vec<ImportedCostyle>, Vec<String>), CoreError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let file_name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported Style".to_owned());
    match ext.as_str() {
        "costyle" => {
            let bytes = read_capped(path, MAX_COSTYLE_BYTES)?;
            Ok((
                vec![import_costyle_bytes(&bytes, &stem, &file_name)?],
                Vec::new(),
            ))
        }
        "costylepack" => {
            let bytes = read_capped(path, MAX_COSTYLEPACK_BYTES)?;
            let (entries, mut warnings) = read_costylepack(&bytes)?;
            let mut styles = Vec::with_capacity(entries.len());
            for e in entries {
                let base = e.name.rsplit('/').next().unwrap_or(&e.name);
                let entry_stem = base
                    .rsplit_once('.')
                    .map(|(s, _)| s)
                    .unwrap_or(base)
                    .to_owned();
                match import_costyle_bytes(&e.data, &entry_stem, &format!("{file_name}:{}", e.name))
                {
                    Ok(s) => styles.push(s),
                    Err(err) => warnings.push(format!("{}: {err}", e.name)),
                }
            }
            if styles.is_empty() {
                return Err(CoreError::Validation(format!(
                    "{} contains no importable .costyle entries",
                    path.display()
                )));
            }
            Ok((styles, warnings))
        }
        _ => Err(CoreError::Validation(format!(
            "{} is not a .costyle or .costylepack file",
            path.display()
        ))),
    }
}

/// Imports a `.costyle` / `.costylepack` and saves every converted style as a regular User
/// Style in `dir` (atomic writes via [`save_user_style_in_dir`]).
///
/// Existing styles with the same slug are skipped (and reported) unless `overwrite` is `true`.
/// With `dry_run`, nothing is written but the outcomes describe what would happen.
pub fn import_style_file_into_dir(
    path: &Path,
    dir: &Path,
    overwrite: bool,
    dry_run: bool,
) -> Result<(Vec<CostyleSaveOutcome>, Vec<String>), CoreError> {
    let (styles, warnings) = import_style_file(path)?;
    let mut outcomes = Vec::with_capacity(styles.len());
    let mut used: BTreeSet<String> = BTreeSet::new();
    for ImportedCostyle { style, report } in styles {
        let slug = style.slug()?;
        let target = dir.join(format!("{slug}.json"));
        let skipped = if !used.insert(slug.clone()) {
            Some(format!(
                "another style in this import already uses slug '{slug}'"
            ))
        } else if target.exists() && !overwrite {
            Some(format!(
                "User Style '{slug}' already exists (pass overwrite to replace it)"
            ))
        } else {
            None
        };
        let path = if skipped.is_some() {
            None
        } else if dry_run {
            Some(target)
        } else {
            Some(save_user_style_in_dir(dir, &style)?)
        };
        outcomes.push(CostyleSaveOutcome {
            name: style.name.clone(),
            slug,
            path,
            skipped,
            report,
        });
    }
    Ok((outcomes, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::{CurveChannelPatch, ScalarOp};

    const BASIC: &str = include_str!("../tests/fixtures/costyle/basic.costyle");
    const CURVES: &str = include_str!("../tests/fixtures/costyle/curves_levels.costyle");
    const UNKNOWN: &str = include_str!("../tests/fixtures/costyle/unknown_keys.costyle");

    fn approx(op: Option<ScalarOp>, expected: f32) {
        match op {
            Some(ScalarOp::Set(v)) => {
                assert!((v - expected).abs() < 1e-4, "expected {expected}, got {v}")
            }
            other => panic!("expected Set({expected}), got {other:?}"),
        }
    }

    #[test]
    fn basic_fixture_maps_scalars_with_documented_scales() {
        let imp = import_costyle_bytes(BASIC.as_bytes(), "fallback", "basic.costyle").unwrap();
        assert_eq!(imp.style.name, "Warm Matte");
        assert_eq!(imp.report.engine.as_deref(), Some("1300"));
        let p = &imp.style.patch;
        approx(p.exposure, 0.5);
        approx(p.contrast, 0.12);
        approx(p.brightness, -0.05);
        approx(p.saturation, -0.2);
        approx(p.highlights, -0.3);
        approx(p.shadows, 0.25);
        approx(p.clarity, 0.15);
        approx(p.structure, 0.1);
        approx(p.vignette, -0.25);
        approx(p.grain, 0.3);
        approx(p.sharpen, 0.18);
        approx(p.sharpen_radius, 0.8);
        // Metadata and geometry are reported, never silently dropped.
        assert!(imp.report.ignored.iter().any(|n| n.key == "UUID"));
        assert!(imp.report.ignored.iter().any(|n| n.key == "Rotation"));
        assert!(imp.report.unknown.is_empty());
        assert!(imp.style.groups.iter().any(|g| g == "tone"));
        assert!(imp.style.patch.geometry.is_none());
    }

    #[test]
    fn color_balance_gains_round_trip_through_wheel_model() {
        // Warm highlight gains -> positive red/negative blue direction.
        let w = rgb_gains_to_wheel([1.1, 1.0, 0.9]);
        assert!(w.hue_x > 0.0);
        assert!(
            w.hue_y > 0.0,
            "less blue than green tilts toward +Y (green/yellow)"
        );
        // Re-derive gains through the forward model and compare chroma ratios.
        let tr = w.hue_x;
        let tg = -0.5 * w.hue_x + 0.866_025_4 * w.hue_y;
        let tb = -0.5 * w.hue_x - 0.866_025_4 * w.hue_y;
        let g = [tr, tg, tb].map(|t| 2f32.powf(t * 0.65 + w.luma * 0.75));
        let ratio_in = 1.1f32 / 0.9;
        let ratio_out = g[0] / g[2];
        assert!(
            (ratio_in - ratio_out).abs() < 1e-3,
            "{ratio_in} vs {ratio_out}"
        );
        assert!(rgb_gains_to_wheel([1.0, 1.0, 1.0]).is_neutral());
    }

    #[test]
    fn curves_and_levels_fixture() {
        let imp = import_costyle_bytes(CURVES.as_bytes(), "Curves Fixture", "c.costyle").unwrap();
        // No Name key -> fallback.
        assert_eq!(imp.style.name, "Curves Fixture");
        let curves = imp.style.patch.curves.as_ref().expect("curves");
        match &curves.rgb {
            Some(CurveChannelPatch::Set(pts)) => {
                assert_eq!(pts.len(), 3);
                assert!((pts[0][1] - 0.06).abs() < 1e-4);
            }
            other => panic!("rgb curve missing: {other:?}"),
        }
        match &curves.red {
            // 0..255 scale auto-detected.
            Some(CurveChannelPatch::Set(pts)) => assert!((pts[1][1] - 140.0 / 255.0).abs() < 1e-4),
            other => panic!("red curve missing: {other:?}"),
        }
        let levels = imp.style.patch.levels.as_ref().expect("levels");
        approx(levels.in_black, 10.0 / 255.0);
        approx(levels.in_white, 245.0 / 255.0);
        assert!(imp.style.patch.highlights_wheel.is_some() || imp.style.patch.wheels.is_some());
    }

    #[test]
    fn unknown_and_unsupported_keys_are_reported() {
        let imp = import_costyle_bytes(UNKNOWN.as_bytes(), "x", "u.costyle").unwrap();
        let unknown: Vec<&str> = imp.report.unknown.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(unknown, vec!["FancyNewTool", "AnotherUnknown"]);
        assert!(
            imp.report
                .unsupported
                .iter()
                .any(|n| n.key == "WhiteBalance")
        );
        assert!(
            imp.report
                .unsupported
                .iter()
                .any(|n| n.key == "ColorCorrections")
        );
        // Invalid value is surfaced, not dropped.
        assert!(
            imp.report
                .unsupported
                .iter()
                .any(|n| n.key == "Contrast" && n.reason.contains("invalid"))
        );
        assert_eq!(imp.report.warnings.len(), 1, "{:?}", imp.report.warnings);
        assert!(imp.report.warnings[0].contains("nested"));
    }

    #[test]
    fn rejects_doctype_entities_and_malformed_xml() {
        let bomb = r#"<?xml version="1.0"?>
<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;">]>
<SL><E K="Name" V="&lol2;"/></SL>"#;
        let err = parse_costyle_xml(bomb.as_bytes()).unwrap_err().to_string();
        assert!(err.contains("DOCTYPE"), "{err}");
        let ent = r#"<SL><E K="Name" V="&ext;"/></SL>"#;
        assert!(parse_costyle_xml(ent.as_bytes()).is_err());
        assert!(parse_costyle_xml(b"<SL><E K=\"a\" V=\"1\"></SL>").is_err());
        assert!(parse_costyle_xml(b"<Other/>").is_err());
        assert!(parse_costyle_xml(b"<SL><E K=\"a\" K=\"b\"/></SL>").is_err());
        let huge = vec![b' '; MAX_COSTYLE_BYTES + 1];
        assert!(parse_costyle_xml(&huge).is_err());
        let deep = format!("<SL>{}{}</SL>", "<a>".repeat(40), "</a>".repeat(40));
        assert!(parse_costyle_xml(deep.as_bytes()).is_err());
        // Predefined + numeric entities decode.
        let ok = parse_costyle_xml(b"<SL><E K=\"Name\" V=\"A &amp; B &#x41;\"/></SL>").unwrap();
        assert_eq!(ok.entries[0].1, "A & B A");
    }

    /// Builds a tiny ZIP (stored or deflated) in memory.
    fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflate) in entries {
            let comp = if *deflate {
                miniz_oxide::deflate::compress_to_vec(data, 6)
            } else {
                data.to_vec()
            };
            let off = out.len() as u32;
            let crc = crc32(data);
            let method: u16 = if *deflate { 8 } else { 0 };
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&[0; 4]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn costylepack_reads_stored_and_deflated_entries_and_skips_unsafe_names() {
        let zip = build_zip(&[
            ("Pack/Warm.costyle", BASIC.as_bytes(), true),
            ("Pack/Curves.costyle", CURVES.as_bytes(), false),
            ("../evil.costyle", BASIC.as_bytes(), false),
            ("__MACOSX/._Warm.costyle", b"junk", false),
            ("readme.txt", b"hello", false),
        ]);
        let (entries, warnings) = read_costylepack(&zip).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Pack/Warm.costyle", "Pack/Curves.costyle"]);
        assert_eq!(entries[0].data, BASIC.as_bytes());
        assert_eq!(warnings.len(), 3, "{warnings:?}");

        // CRC corruption is detected.
        let mut bad = build_zip(&[("a.costyle", BASIC.as_bytes(), false)]);
        let pos = bad.windows(4).position(|w| w == b"<SL ").unwrap();
        bad[pos + 1] = b'X';
        assert!(read_costylepack(&bad).is_err());

        // Declared-size zip bomb: deflate data larger than the declared size fails to inflate.
        let big = vec![b'a'; 200_000];
        let mut bomb = build_zip(&[("b.costyle", &big, true)]);
        // Patch the central directory's uncompressed size down to 10 bytes.
        let cd = bomb
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x01, 0x02])
            .unwrap();
        bomb[cd + 24..cd + 28].copy_from_slice(&10u32.to_le_bytes());
        assert!(read_costylepack(&bomb).is_err());
    }

    #[test]
    fn import_into_dir_saves_user_styles_and_respects_overwrite() {
        let dir = std::env::temp_dir().join(format!(
            "rune-costyle-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pack_path = dir.join("Looks.costylepack");
        std::fs::write(
            &pack_path,
            build_zip(&[
                ("Warm.costyle", BASIC.as_bytes(), true),
                ("Curves Fixture.costyle", CURVES.as_bytes(), true),
            ]),
        )
        .unwrap();
        let styles_dir = dir.join("styles");
        let (dry, _) = import_style_file_into_dir(&pack_path, &styles_dir, false, true).unwrap();
        assert_eq!(dry.len(), 2);
        assert!(!styles_dir.exists(), "dry run must not write");

        let (out, _) = import_style_file_into_dir(&pack_path, &styles_dir, false, false).unwrap();
        assert!(out.iter().all(|o| o.skipped.is_none() && o.path.is_some()));
        let listed = crate::styles::list_user_styles_in_dir(&styles_dir).unwrap();
        assert_eq!(listed.len(), 2);

        let (again, _) = import_style_file_into_dir(&pack_path, &styles_dir, false, false).unwrap();
        assert!(again.iter().all(|o| o.skipped.is_some()));
        let (forced, _) = import_style_file_into_dir(&pack_path, &styles_dir, true, false).unwrap();
        assert!(forced.iter().all(|o| o.skipped.is_none()));

        // Single .costyle file path + applying it is a regular user style.
        let single = dir.join("Warm Matte.costyle");
        std::fs::write(&single, BASIC).unwrap();
        let (styles, _) = import_style_file(&single).unwrap();
        let mut recipe = DevelopRecipe::default();
        crate::styles::apply_style_to_recipe(&mut recipe, &styles[0].style, 1.0).unwrap();
        assert!((recipe.exposure - 0.5).abs() < 1e-5);
        assert!(import_style_file(&dir.join("nope.txt")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
