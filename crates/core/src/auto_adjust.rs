//! Configurable **Auto Adjust** (Capture One `⌘L`) plus geometric auto-analysis
//! (**Auto Rotate / Straighten** and **Auto Keystone**).
//!
//! Every tool computes values for *existing* develop parameters and is returned as a sparse
//! [`RecipePatch`], so GUI, `rd edit --auto …`, and MCP `auto` all mutate recipes through the
//! same validated path.
//!
//! Geometric analysis renders a small luminance grid of the **oriented frame** through the real
//! [`GeometryParams::oriented_to_source_uv_unclamped`] mapping (the same mapping the WGSL shader
//! and CPU export use), so 90° rotation and flips are honoured and "vertical" always means
//! vertical in the output.
//!
//! - **Straighten:** Sobel gradients → magnitude-weighted line-orientation histogram folded
//!   into `±45°` (horizontal and vertical structures vote together) → refined peak.
//! - **Keystone:** near-vertical (or near-horizontal) edge directions are regressed against
//!   their position; the convergence slope is matched by bisection against the slope the
//!   keystone homography itself predicts for straight output lines.

use std::collections::BTreeSet;
use std::path::PathBuf;

use half::f16;
use serde::{Deserialize, Serialize};

use crate::{
    DevelopRecipe, GeometryParams, WbPreset, auto_exposure_and_tone, auto_white_balance,
    color_science::auto_levels_with_clip,
    patch::{GeometryPatch, LensPatch, LevelsPatch, RecipePatch, ScalarOp},
};

/// One tool the configurable Auto Adjust can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoTool {
    /// White balance (`temperature` / `tint`).
    Wb,
    /// Exposure (`exposure`).
    Exposure,
    /// HDR recovery (`highlights` / `shadows`).
    Hdr,
    /// Contrast (`contrast`).
    Contrast,
    /// Master Levels black/white points (`levels.*`).
    Levels,
    /// Auto Rotate / Straighten (`geometry.straighten_deg`).
    Rotate,
    /// Auto Keystone (`geometry.keystone_vertical` / `keystone_horizontal`).
    Keystone,
    /// Auto Dehaze (`dehaze`, dark-channel prior).
    Dehaze,
    /// Auto CA Analyze (`lens.chromatic_aberration`, red/blue edge alignment to green).
    Ca,
}

impl AutoTool {
    pub const ALL: [Self; 9] = [
        Self::Wb,
        Self::Exposure,
        Self::Hdr,
        Self::Contrast,
        Self::Levels,
        Self::Rotate,
        Self::Keystone,
        Self::Dehaze,
        Self::Ca,
    ];

    /// Capture One's default Auto Adjust checklist (colour/tone tools; geometry off).
    pub const DEFAULT_TOOLS: [Self; 5] = [
        Self::Wb,
        Self::Exposure,
        Self::Hdr,
        Self::Contrast,
        Self::Levels,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Wb => "wb",
            Self::Exposure => "exposure",
            Self::Hdr => "hdr",
            Self::Contrast => "contrast",
            Self::Levels => "levels",
            Self::Rotate => "rotate",
            Self::Keystone => "keystone",
            Self::Dehaze => "dehaze",
            Self::Ca => "ca",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wb => "White Balance",
            Self::Exposure => "Exposure",
            Self::Hdr => "HDR (Highlights / Shadows)",
            Self::Contrast => "Contrast",
            Self::Levels => "Levels",
            Self::Rotate => "Rotate (Straighten)",
            Self::Keystone => "Keystone",
            Self::Dehaze => "Dehaze",
            Self::Ca => "Chromatic Aberration",
        }
    }

    pub fn from_slug(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "wb" | "white_balance" | "white-balance" => Self::Wb,
            "exposure" => Self::Exposure,
            "hdr" | "highlights_shadows" | "highlights-shadows" => Self::Hdr,
            "contrast" | "brightness" => Self::Contrast,
            "levels" => Self::Levels,
            "rotate" | "straighten" | "horizon" => Self::Rotate,
            "keystone" | "perspective" => Self::Keystone,
            "dehaze" | "haze" => Self::Dehaze,
            "ca" | "chromatic_aberration" | "chromatic-aberration" => Self::Ca,
            _ => return None,
        })
    }

    pub fn is_geometry(self) -> bool {
        matches!(self, Self::Rotate | Self::Keystone)
    }
}

/// Valid `--auto` / MCP `auto` mode names (tools plus the `tone` and `all` groups).
pub const AUTO_MODE_HELP: &str = "wb, exposure, hdr, contrast, levels, rotate, keystone, dehaze, ca, tone (exposure+contrast+hdr), all";

const fn default_levels_clip_bps() -> u16 {
    10
}

fn default_tools() -> Vec<AutoTool> {
    AutoTool::DEFAULT_TOOLS.to_vec()
}

/// Persisted Auto Adjust checklist (`~/.config/rune-darkroom/settings.json → auto_adjust`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoAdjustSettings {
    /// Tools run by `⌘L` / `--auto all` / MCP `auto: ["all"]`.
    #[serde(default = "default_tools")]
    pub tools: Vec<AutoTool>,
    /// Auto Levels shadow/highlight clipping threshold in basis points (`10` = `0.1%`,
    /// clamped to `0..=500`).
    #[serde(default = "default_levels_clip_bps")]
    pub levels_clip_bps: u16,
}

impl Default for AutoAdjustSettings {
    fn default() -> Self {
        Self {
            tools: default_tools(),
            levels_clip_bps: default_levels_clip_bps(),
        }
    }
}

impl AutoAdjustSettings {
    /// JSON key inside `settings.json`.
    pub const SETTINGS_KEY: &'static str = "auto_adjust";
    pub const MAX_LEVELS_CLIP_BPS: u16 = 500;

    /// `~/.config/rune-darkroom/settings.json` (shared with the GUI & MCP settings).
    pub fn settings_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".config")
                .join("rune-darkroom")
                .join("settings.json"),
        )
    }

    /// Parses the `auto_adjust` object from a full `settings.json` document (defaults when
    /// missing or malformed so legacy settings keep loading).
    pub fn from_settings_json(text: &str) -> Self {
        serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .and_then(|v| v.get(Self::SETTINGS_KEY).cloned())
            .and_then(|v| serde_json::from_value::<Self>(v).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    /// Loads from [`Self::settings_path`], falling back to defaults.
    pub fn load() -> Self {
        Self::settings_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| Self::from_settings_json(&t))
            .unwrap_or_default()
    }

    /// Deduplicated, canonically ordered tools and clamped clip threshold.
    pub fn sanitized(mut self) -> Self {
        let set: BTreeSet<AutoTool> = self.tools.iter().copied().collect();
        self.tools = set.into_iter().collect();
        self.levels_clip_bps = self.levels_clip_bps.min(Self::MAX_LEVELS_CLIP_BPS);
        self
    }

    /// Compact single-line JSON (for embedding in the hand-written GUI settings file).
    pub fn to_json_compact(&self) -> String {
        serde_json::to_string(&self.clone().sanitized()).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn levels_clip_fraction(&self) -> f32 {
        f32::from(self.levels_clip_bps.min(Self::MAX_LEVELS_CLIP_BPS)) / 10_000.0
    }

    pub fn contains(&self, tool: AutoTool) -> bool {
        self.tools.contains(&tool)
    }

    /// Toggles `tool` in the checklist, returning whether it is now enabled.
    pub fn toggle(&mut self, tool: AutoTool) -> bool {
        let on = if let Some(i) = self.tools.iter().position(|t| *t == tool) {
            self.tools.remove(i);
            false
        } else {
            self.tools.push(tool);
            true
        };
        *self = self.clone().sanitized();
        on
    }
}

/// Parses comma/array-style tool names (e.g. `--auto-tools wb,exposure`).
pub fn parse_auto_tools<S: AsRef<str>>(items: &[S]) -> Result<Vec<AutoTool>, String> {
    let mut out = BTreeSet::new();
    for raw in items {
        let s = raw.as_ref().trim();
        if s.is_empty() {
            continue;
        }
        match AutoTool::from_slug(s) {
            Some(t) => {
                out.insert(t);
            }
            None => {
                let valid: Vec<&str> = AutoTool::ALL.iter().map(|t| t.slug()).collect();
                return Err(format!(
                    "Unknown auto tool '{s}'. Valid: {}",
                    valid.join(", ")
                ));
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// Expands `--auto` modes (`tone`, `all`, or tool names) into a canonical tool list, using
/// `all_tools` for `all`.
pub fn resolve_auto_modes<S: AsRef<str>>(
    modes: &[S],
    all_tools: &[AutoTool],
) -> Result<Vec<AutoTool>, String> {
    let mut out = BTreeSet::new();
    for raw in modes {
        let m = raw.as_ref().trim().to_ascii_lowercase();
        match m.as_str() {
            "" => {}
            "all" => out.extend(all_tools.iter().copied()),
            "tone" => out.extend([AutoTool::Exposure, AutoTool::Contrast, AutoTool::Hdr]),
            other => match AutoTool::from_slug(other) {
                Some(t) => {
                    out.insert(t);
                }
                None => {
                    return Err(format!(
                        "Unknown auto mode '{other}'. Valid: {AUTO_MODE_HELP}"
                    ));
                }
            },
        }
    }
    Ok(out.into_iter().collect())
}

/// Borrowed linear `RGBA16Float` buffer used for spatial (geometry) analysis.
#[derive(Clone, Copy, Debug)]
pub struct AnalysisImage<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba16f: &'a [f16],
}

impl AnalysisImage<'_> {
    fn is_valid(&self) -> bool {
        let need = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(4));
        self.width >= 8 && self.height >= 8 && need.is_some_and(|n| self.rgba16f.len() >= n)
    }

    fn luma_at(&self, x: usize, y: usize) -> f32 {
        let i = (y * self.width as usize + x) * 4;
        let r = self.rgba16f[i].to_f32();
        let g = self.rgba16f[i + 1].to_f32();
        let b = self.rgba16f[i + 2].to_f32();
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if y.is_finite() { y.max(0.0) } else { 0.0 }
    }

    /// Bilinear perceptual (`sqrt`) luminance at source UV.
    fn sample(&self, u: f32, v: f32) -> f32 {
        let w = self.width as usize;
        let h = self.height as usize;
        let fx = (u * self.width as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (v * self.height as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let a = self.luma_at(x0, y0) * (1.0 - tx) + self.luma_at(x1, y0) * tx;
        let b = self.luma_at(x0, y1) * (1.0 - tx) + self.luma_at(x1, y1) * tx;
        (a * (1.0 - ty) + b * ty).sqrt()
    }
}

/// Oriented-frame analysis grid edge length (longest side, pixels).
const GRID_EDGE: u32 = 384;

struct Grid {
    w: usize,
    h: usize,
    luma: Vec<f32>,
    valid: Vec<bool>,
}

/// Renders the oriented frame of `img` under `geo` (crop ignored) into a small luma grid.
fn render_oriented(img: &AnalysisImage, geo: &GeometryParams) -> Grid {
    let [ow, oh] = geo.oriented_size(img.width, img.height);
    // Never upsample: interpolation staircases bias orientation estimates toward the axes.
    let scale = (GRID_EDGE as f32 / ow.max(oh) as f32).min(1.0);
    let w = ((ow as f32 * scale).round() as usize).clamp(8, GRID_EDGE as usize);
    let h = ((oh as f32 * scale).round() as usize).clamp(8, GRID_EDGE as usize);
    let mut luma = vec![0.0; w * h];
    let mut valid = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let ou = (x as f32 + 0.5) / w as f32;
            let ov = (y as f32 + 0.5) / h as f32;
            let [su, sv] = geo.oriented_to_source_uv_unclamped(ou, ov, img.width, img.height);
            if (0.0..=1.0).contains(&su) && (0.0..=1.0).contains(&sv) {
                luma[y * w + x] = img.sample(su, sv);
                valid[y * w + x] = true;
            }
        }
    }
    Grid { w, h, luma, valid }
}

/// One significant edge pixel: position (normalised `0..1`) and line direction in pixels.
#[derive(Clone, Copy)]
struct Edge {
    x: f32,
    y: f32,
    /// Line direction angle, visual counter-clockwise positive, folded to `[-90°, 90°)`.
    angle_deg: f32,
    weight: f32,
}

/// Separable `[1 2 1]/4` binomial blur over valid pixels (applied twice ≈ Gaussian σ≈1).
fn blur(g: &Grid, src: &[f32]) -> Vec<f32> {
    let (w, h) = (g.w, g.h);
    let mut tmp = src.to_vec();
    for y in 0..h {
        for x in 1..w.saturating_sub(1) {
            let i = y * w + x;
            if g.valid[i - 1] && g.valid[i] && g.valid[i + 1] {
                tmp[i] = 0.25 * src[i - 1] + 0.5 * src[i] + 0.25 * src[i + 1];
            }
        }
    }
    let mut out = tmp.clone();
    for y in 1..h.saturating_sub(1) {
        for x in 0..w {
            let i = y * w + x;
            if g.valid[i - w] && g.valid[i] && g.valid[i + w] {
                out[i] = 0.25 * tmp[i - w] + 0.5 * tmp[i] + 0.25 * tmp[i + w];
            }
        }
    }
    out
}

/// Structure-tensor edge orientations (5×5 window over smoothed Sobel gradients), which avoid
/// the axis bias plain per-pixel Sobel angles show on thin, aliased lines.
fn sobel_edges(g: &Grid) -> Vec<Edge> {
    let (w, h) = (g.w, g.h);
    if w < 8 || h < 8 {
        return Vec::new();
    }
    let smooth = blur(g, &blur(g, &blur(g, &blur(g, &g.luma))));
    let n = w * h;
    let (mut jxx, mut jyy, mut jxy) = (vec![0.0_f32; n], vec![0.0_f32; n], vec![0.0_f32; n]);
    let mut ok = vec![false; n];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            if !(y - 1..=y + 1).all(|yy| (x - 1..=x + 1).all(|xx| g.valid[yy * w + xx])) {
                continue;
            }
            let p = |dx: isize, dy: isize| {
                smooth[(y as isize + dy) as usize * w + (x as isize + dx) as usize]
            };
            // Scharr kernel: far better rotational accuracy than Sobel at small angles.
            let gx =
                3.0 * (p(1, -1) + p(1, 1) - p(-1, -1) - p(-1, 1)) + 10.0 * (p(1, 0) - p(-1, 0));
            let gy =
                3.0 * (p(-1, 1) + p(1, 1) - p(-1, -1) - p(1, -1)) + 10.0 * (p(0, 1) - p(0, -1));
            let i = y * w + x;
            jxx[i] = gx * gx;
            jyy[i] = gy * gy;
            jxy[i] = gx * gy;
            ok[i] = gx.is_finite() && gy.is_finite();
        }
    }
    const R: usize = 5;
    let mut raw = Vec::new();
    let mut mags = Vec::new();
    for y in R + 1..h - R - 1 {
        for x in R + 1..w - R - 1 {
            if !ok[y * w + x] {
                continue;
            }
            let (mut a, mut b, mut c, mut cnt) = (0.0_f32, 0.0_f32, 0.0_f32, 0usize);
            for yy in y - R..=y + R {
                for xx in x - R..=x + R {
                    let i = yy * w + xx;
                    if ok[i] {
                        a += jxx[i];
                        b += jyy[i];
                        c += jxy[i];
                        cnt += 1;
                    }
                }
            }
            if cnt < 60 {
                continue;
            }
            let energy = a + b;
            if energy <= 1e-8 {
                continue;
            }
            let coherence = ((a - b).powi(2) + 4.0 * c * c).sqrt() / energy;
            let mag = (energy / cnt as f32).sqrt() * coherence;
            if mag.is_finite() && mag > 1e-4 {
                // Dominant gradient direction φ (y-down maths angle); line CCW angle α = 90° − φ.
                let phi = 0.5 * (2.0 * c).atan2(a - b);
                mags.push(mag);
                raw.push((x, y, 90.0 - phi.to_degrees(), mag));
            }
        }
    }
    if mags.is_empty() {
        return Vec::new();
    }
    mags.sort_by(f32::total_cmp);
    // Keep the strongest ~15% coherent structures (and an absolute floor against flat noise).
    let thresh = mags[((mags.len() - 1) as f32 * 0.85) as usize].max(0.02);
    raw.into_iter()
        .filter(|r| r.3 >= thresh)
        .map(|(x, y, a, mag)| {
            let a = (a + 90.0).rem_euclid(180.0) - 90.0;
            Edge {
                x: (x as f32 + 0.5) / w as f32,
                y: (y as f32 + 0.5) / h as f32,
                angle_deg: a,
                weight: mag,
            }
        })
        .collect()
}

#[inline]
fn fold45(a: f32) -> f32 {
    (a + 45.0).rem_euclid(90.0) - 45.0
}

/// Auto Rotate / Straighten estimate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StraightenEstimate {
    /// Absolute `geometry.straighten_deg` to apply (`-45..=45`).
    pub straighten_deg: f32,
    /// Residual tilt detected in the current oriented frame (degrees, CCW positive).
    pub detected_tilt_deg: f32,
    /// Fraction of edge energy supporting the dominant orientation (`0..1`).
    pub confidence: f32,
    pub edge_samples: usize,
}

const MIN_EDGES: usize = 120;

/// Detects the dominant horizon / vertical-line tilt. Returns `None` when the photo has no
/// dominant straight structure (e.g. portraits, foliage).
pub fn auto_straighten(
    img: &AnalysisImage,
    geometry: &GeometryParams,
) -> Option<StraightenEstimate> {
    if !img.is_valid() {
        return None;
    }
    let mut geo = *geometry;
    geo.straighten_deg = 0.0;
    geo.keystone_vertical = 0.0;
    geo.keystone_horizontal = 0.0;
    geo.keystone_aspect = 0.0;
    let edges = sobel_edges(&render_oriented(img, &geo));
    if edges.len() < MIN_EDGES {
        return None;
    }
    const BIN: f32 = 0.25;
    const NB: usize = (90.0 / BIN) as usize;
    let mut hist = vec![0.0_f64; NB];
    let mut total = 0.0_f64;
    for e in &edges {
        let f = fold45(e.angle_deg);
        let b = (((f + 45.0) / BIN) as usize).min(NB - 1);
        hist[b] += e.weight as f64;
        total += e.weight as f64;
    }
    // Circular box smoothing over ±1° and peak search.
    let half = (1.0 / BIN) as isize;
    let window = |c: usize| -> f64 {
        (-half..=half)
            .map(|d| hist[(c as isize + d).rem_euclid(NB as isize) as usize])
            .sum()
    };
    let (peak, peak_mass) = (0..NB)
        .map(|c| (c, window(c)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let confidence = (peak_mass / total.max(1e-9)) as f32;
    // Uniform expectation for a ±1° window is ~2.2%; demand a clear dominant structure.
    if confidence < 0.08 {
        return None;
    }
    let center = -45.0 + (peak as f32 + 0.5) * BIN;
    // Weighted circular mean of folded angles within ±1.5° of the peak.
    let (mut sw, mut sa) = (0.0_f64, 0.0_f64);
    for e in &edges {
        let d = fold45(fold45(e.angle_deg) - center);
        if d.abs() <= 1.5 {
            sw += e.weight as f64;
            sa += (e.weight * d) as f64;
        }
    }
    let tilt = fold45(center + (sa / sw.max(1e-9)) as f32);
    Some(StraightenEstimate {
        straighten_deg: tilt.clamp(-45.0, 45.0),
        detected_tilt_deg: tilt,
        confidence,
        edge_samples: edges.len(),
    })
}

/// Auto Keystone estimate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeystoneEstimate {
    /// Solved `geometry.keystone_vertical` (`None` if not requested or not detectable).
    pub keystone_vertical: Option<f32>,
    /// Solved `geometry.keystone_horizontal` (`None` if not requested or not detectable).
    pub keystone_horizontal: Option<f32>,
    /// Measured convergence slopes (degrees of lean per unit of normalised position).
    pub vertical_convergence: Option<f32>,
    pub horizontal_convergence: Option<f32>,
    /// `true` when a solution was clamped to `±1`.
    pub clamped: bool,
}

/// Robust weighted line fit `deviation = a + k·(pos − 0.5)` (two-pass MAD trimming).
fn fit_convergence(samples: &[(f32, f32, f32)]) -> Option<f32> {
    let fit = |pts: &[(f32, f32, f32)]| -> Option<(f32, f32)> {
        let (mut sw, mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
        for &(p, d, w) in pts {
            let (x, y, w) = ((p - 0.5) as f64, d as f64, w as f64);
            sw += w;
            sx += w * x;
            sy += w * y;
            sxx += w * x * x;
            sxy += w * x * y;
        }
        let den = sw * sxx - sx * sx;
        if sw <= 0.0 || den.abs() < 1e-9 {
            return None;
        }
        let k = (sw * sxy - sx * sy) / den;
        let a = (sy - k * sx) / sw;
        Some((a as f32, k as f32))
    };
    let (a, k) = fit(samples)?;
    let mut res: Vec<f32> = samples
        .iter()
        .map(|&(p, d, _)| (d - (a + k * (p - 0.5))).abs())
        .collect();
    let mut sorted = res.clone();
    sorted.sort_by(f32::total_cmp);
    let mad = sorted[sorted.len() / 2].max(0.05);
    let kept: Vec<(f32, f32, f32)> = samples
        .iter()
        .zip(res.drain(..))
        .filter(|(_, r)| *r <= 2.5 * mad)
        .map(|(s, _)| *s)
        .collect();
    if kept.len() < MIN_EDGES / 2 {
        return None;
    }
    // Positions must span the frame for a meaningful slope.
    let (lo, hi) = kept.iter().fold((f32::MAX, f32::MIN), |(lo, hi), s| {
        (lo.min(s.0), hi.max(s.0))
    });
    if hi - lo < 0.3 {
        return None;
    }
    fit(&kept).map(|(_, k)| k)
}

/// Convergence slope that the keystone homography predicts for lines that are perfectly
/// vertical (`vertical = true`) or horizontal in the corrected output.
fn predicted_convergence(geo: &GeometryParams, vertical: bool, w: f32, h: f32) -> Option<f32> {
    let mut samples = Vec::new();
    for &t in &[0.15_f32, 0.3, 0.5, 0.7, 0.85] {
        let (p0, p1) = if vertical {
            (geo.apply_keystone_uv(t, 0.2), geo.apply_keystone_uv(t, 0.8))
        } else {
            (geo.apply_keystone_uv(0.2, t), geo.apply_keystone_uv(0.8, t))
        };
        let dx = (p1[0] - p0[0]) * w;
        let dy = (p1[1] - p0[1]) * h;
        // Position where the (straight) source line crosses the centre row / column.
        let (pos, dev) = if vertical {
            let t = (0.5 - p0[1]) / (p1[1] - p0[1]);
            (p0[0] + t * (p1[0] - p0[0]), dx.atan2(dy).to_degrees())
        } else {
            let t = (0.5 - p0[0]) / (p1[0] - p0[0]);
            (p0[1] + t * (p1[1] - p0[1]), (-dy).atan2(dx).to_degrees())
        };
        if !pos.is_finite() {
            continue;
        }
        samples.push((pos, dev, 1.0));
    }
    // Exact 5-point LS (no trimming needed for synthetic predictions).
    let n = samples.len() as f32;
    let mx = samples.iter().map(|s| s.0 - 0.5).sum::<f32>() / n;
    let my = samples.iter().map(|s| s.1).sum::<f32>() / n;
    let sxy: f32 = samples.iter().map(|s| (s.0 - 0.5 - mx) * (s.1 - my)).sum();
    let sxx: f32 = samples.iter().map(|s| (s.0 - 0.5 - mx).powi(2)).sum();
    (sxx > 1e-9).then(|| sxy / sxx)
}

fn solve_keystone(
    base: &GeometryParams,
    vertical: bool,
    target: f32,
    w: f32,
    h: f32,
) -> (f32, bool) {
    let eval = |v: f32| {
        let mut g = *base;
        if vertical {
            g.keystone_vertical = v;
        } else {
            g.keystone_horizontal = v;
        }
        predicted_convergence(&g, vertical, w, h).unwrap_or(0.0)
    };
    let (f_lo, f_hi) = (eval(-1.0), eval(1.0));
    let increasing = f_hi > f_lo;
    let (min_f, max_f) = if increasing {
        (f_lo, f_hi)
    } else {
        (f_hi, f_lo)
    };
    if target <= min_f {
        return (if increasing { -1.0 } else { 1.0 }, true);
    }
    if target >= max_f {
        return (if increasing { 1.0 } else { -1.0 }, true);
    }
    let (mut lo, mut hi) = (-1.0_f32, 1.0_f32);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        let f = eval(mid);
        if (f < target) == increasing {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (0.5 * (lo + hi), false)
}

/// Detects converging verticals / horizontals and solves keystone corrections.
///
/// Analysis runs on the oriented frame *with* the current straighten angle (so call
/// [`auto_straighten`] first when both are requested) and with keystone reset.
pub fn auto_keystone(
    img: &AnalysisImage,
    geometry: &GeometryParams,
    vertical: bool,
    horizontal: bool,
) -> Option<KeystoneEstimate> {
    if !img.is_valid() || !(vertical || horizontal) {
        return None;
    }
    let mut geo = *geometry;
    geo.keystone_vertical = 0.0;
    geo.keystone_horizontal = 0.0;
    let grid = render_oriented(img, &geo);
    let edges = sobel_edges(&grid);
    if edges.len() < MIN_EDGES {
        return None;
    }
    let (w, h) = (grid.w as f32, grid.h as f32);
    // The solver evaluates the homography on a keystone-only geometry with the user's
    // aspect/amount (a near-0% amount is treated as 100% — `run_auto_tools` then sets it).
    let [_, _, aspect, amount] = geometry.sanitized_keystone();
    let solve_geo = GeometryParams {
        keystone_aspect: aspect,
        keystone_amount: if amount < 0.05 { 1.0 } else { amount },
        ..GeometryParams::default()
    };
    let mut solve_geo = solve_geo;

    let mut out = KeystoneEstimate {
        keystone_vertical: None,
        keystone_horizontal: None,
        vertical_convergence: None,
        horizontal_convergence: None,
        clamped: false,
    };
    const NEAR_AXIS_DEG: f32 = 25.0;
    if vertical {
        // Near-vertical lines: deviation from vertical (negative = top leans right).
        let samples: Vec<(f32, f32, f32)> = edges
            .iter()
            .filter_map(|e| {
                let dev = if e.angle_deg >= 0.0 {
                    90.0 - e.angle_deg
                } else {
                    -90.0 - e.angle_deg
                };
                let delta = -dev;
                // Project onto the centre row so every pixel of one line shares one position
                // (avoids regression dilution from positions varying along a tilted line).
                let x_c = e.x + (0.5 - e.y) * (h / w) * delta.to_radians().tan();
                (dev.abs() <= NEAR_AXIS_DEG).then_some((x_c, delta, e.weight))
            })
            .collect();
        if samples.len() >= MIN_EDGES {
            out.vertical_convergence = fit_convergence(&samples);
        }
    }
    if horizontal {
        let samples: Vec<(f32, f32, f32)> = edges
            .iter()
            .filter(|e| e.angle_deg.abs() <= NEAR_AXIS_DEG)
            .map(|e| {
                let y_c = e.y - (0.5 - e.x) * (w / h) * e.angle_deg.to_radians().tan();
                (y_c, e.angle_deg, e.weight)
            })
            .collect();
        if samples.len() >= MIN_EDGES {
            out.horizontal_convergence = fit_convergence(&samples);
        }
    }
    // Vertical and horizontal keystone couple through the shared homography denominator, so
    // alternate the two 1-D solves a few times.
    for _ in 0..3 {
        if let Some(k) = out.vertical_convergence {
            let (v, _) = solve_keystone(&solve_geo, true, k, w, h);
            solve_geo.keystone_vertical = v;
        }
        if let Some(k) = out.horizontal_convergence {
            let (v, _) = solve_keystone(&solve_geo, false, k, w, h);
            solve_geo.keystone_horizontal = v;
        }
    }
    if let Some(k) = out.vertical_convergence {
        let (v, c) = solve_keystone(&solve_geo, true, k, w, h);
        out.keystone_vertical = Some(v);
        out.clamped |= c;
    }
    if let Some(k) = out.horizontal_convergence {
        let (v, c) = solve_keystone(&solve_geo, false, k, w, h);
        out.keystone_horizontal = Some(v);
        out.clamped |= c;
    }
    (out.keystone_vertical.is_some() || out.keystone_horizontal.is_some()).then_some(out)
}

/// Result of running a set of Auto Adjust tools.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AutoAdjustOutcome {
    pub patch: RecipePatch,
    pub applied: Vec<AutoTool>,
    /// Tools that could not produce a result, with a human-readable reason.
    pub skipped: Vec<(AutoTool, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub straighten: Option<StraightenEstimate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keystone: Option<KeystoneEstimate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dehaze: Option<crate::auto_dehaze::DehazeEstimate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca: Option<crate::auto_ca::CaEstimate>,
}

/// Runs `tools` on a photo and returns a sparse patch for its recipe.
///
/// `proxy` is the linear histogram proxy (colour/tone tools); `image` is the linear buffer for
/// geometry tools (`Rotate` / `Keystone` are skipped when `None`).
pub fn run_auto_tools(
    tools: &[AutoTool],
    proxy: &[[f32; 3]],
    image: Option<&AnalysisImage>,
    recipe: &DevelopRecipe,
    settings: &AutoAdjustSettings,
) -> AutoAdjustOutcome {
    let tools: BTreeSet<AutoTool> = tools.iter().copied().collect();
    let mut out = AutoAdjustOutcome::default();
    let p = &mut out.patch;

    if tools.contains(&AutoTool::Wb) {
        let (t, ti) = auto_white_balance(proxy);
        p.temperature = Some(ScalarOp::Set(t));
        p.tint = Some(ScalarOp::Set(ti));
        p.wb_preset = Some(WbPreset::Custom);
        out.applied.push(AutoTool::Wb);
    }
    if tools.contains(&AutoTool::Exposure)
        || tools.contains(&AutoTool::Contrast)
        || tools.contains(&AutoTool::Hdr)
    {
        let (e, c, hi, sh) = auto_exposure_and_tone(proxy);
        if tools.contains(&AutoTool::Exposure) {
            p.exposure = Some(ScalarOp::Set(e));
            out.applied.push(AutoTool::Exposure);
        }
        if tools.contains(&AutoTool::Hdr) {
            p.highlights = Some(ScalarOp::Set(hi));
            p.shadows = Some(ScalarOp::Set(sh));
            out.applied.push(AutoTool::Hdr);
        }
        if tools.contains(&AutoTool::Contrast) {
            p.contrast = Some(ScalarOp::Set(c));
            out.applied.push(AutoTool::Contrast);
        }
    }
    if tools.contains(&AutoTool::Levels) {
        let lv = auto_levels_with_clip(proxy, settings.levels_clip_fraction());
        p.levels = Some(LevelsPatch {
            reset: Some(true),
            in_black: Some(ScalarOp::Set(lv.in_black)),
            in_mid: Some(ScalarOp::Set(lv.in_mid)),
            in_white: Some(ScalarOp::Set(lv.in_white)),
            out_black: Some(ScalarOp::Set(lv.out_black)),
            out_white: Some(ScalarOp::Set(lv.out_white)),
            ..LevelsPatch::default()
        });
        out.applied.push(AutoTool::Levels);
    }
    if tools.contains(&AutoTool::Dehaze) {
        // Dehaze runs after stages 1–4, so estimate on the recipe with this run's tone patch.
        let mut staged = recipe.clone();
        let est = out
            .patch
            .apply_to(&mut staged, None)
            .ok()
            .and(image)
            .and_then(|img| crate::auto_dehaze::auto_dehaze(img, &staged));
        match est {
            Some(est) => {
                out.patch.dehaze = Some(ScalarOp::Set(est.dehaze));
                out.dehaze = Some(est);
                out.applied.push(AutoTool::Dehaze);
            }
            None => out.skipped.push((
                AutoTool::Dehaze,
                "no image structure to estimate haze from".to_owned(),
            )),
        }
    }
    if tools.contains(&AutoTool::Ca) {
        match image.and_then(crate::auto_ca::auto_ca) {
            Some(est) => {
                out.patch.lens = Some(LensPatch {
                    chromatic_aberration: Some(ScalarOp::Set(est.chromatic_aberration)),
                    ..LensPatch::default()
                });
                out.ca = Some(est);
                out.applied.push(AutoTool::Ca);
            }
            None => out.skipped.push((
                AutoTool::Ca,
                "no off-centre colour edges to align".to_owned(),
            )),
        }
    }

    let mut geo = recipe.geometry;
    let mut geo_patch = GeometryPatch::default();
    if tools.contains(&AutoTool::Rotate) {
        match image.and_then(|img| auto_straighten(img, &geo)) {
            Some(est) => {
                let deg = (est.straighten_deg * 100.0).round() / 100.0;
                geo.straighten_deg = deg;
                geo_patch.straighten_deg = Some(ScalarOp::Set(deg));
                out.straighten = Some(est);
                out.applied.push(AutoTool::Rotate);
            }
            None => out.skipped.push((
                AutoTool::Rotate,
                "no dominant horizon or vertical lines detected".to_owned(),
            )),
        }
    }
    if tools.contains(&AutoTool::Keystone) {
        match image.and_then(|img| auto_keystone(img, &geo, true, true)) {
            Some(est) => {
                let r3 = |v: f32| (v * 1000.0).round() / 1000.0;
                if let Some(v) = est.keystone_vertical {
                    geo_patch.keystone_vertical = Some(ScalarOp::Set(r3(v)));
                }
                if let Some(v) = est.keystone_horizontal {
                    geo_patch.keystone_horizontal = Some(ScalarOp::Set(r3(v)));
                }
                if geo.keystone_amount < 0.05 {
                    geo_patch.keystone_amount = Some(ScalarOp::Set(1.0));
                }
                out.keystone = Some(est);
                out.applied.push(AutoTool::Keystone);
            }
            None => out.skipped.push((
                AutoTool::Keystone,
                "no converging vertical or horizontal lines detected".to_owned(),
            )),
        }
    }
    if geo_patch != GeometryPatch::default() {
        out.patch.geometry = Some(geo_patch);
    }
    out
}

/// Which Levels the Shadow/Highlight eyedroppers set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelsPickChannel {
    /// Master RGB input black/white (keeps colour; brightest channel of the pick is used).
    #[default]
    Master,
    /// Per-channel R/G/B input black/white (also neutralises casts in the picked tones).
    Rgb,
}

impl LevelsPickChannel {
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "master" | "rgb_master" => Some(Self::Master),
            "rgb" | "channels" | "per_channel" => Some(Self::Rgb),
            _ => None,
        }
    }
}

/// Levels eyedropper request: raw (pre-grade) linear RGB samples under the black / white picks
/// plus Target Levels (output values the picked tones map to).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelsPickRequest {
    pub black: Option<[f32; 3]>,
    pub white: Option<[f32; 3]>,
    pub channel: LevelsPickChannel,
    /// Output level for the black pick (`0.0..=0.5`, default `0.0`).
    pub target_black: f32,
    /// Output level for the white pick (`0.5..=1.0`, default `1.0`).
    pub target_white: f32,
}

impl Default for LevelsPickRequest {
    fn default() -> Self {
        Self {
            black: None,
            white: None,
            channel: LevelsPickChannel::Master,
            target_black: 0.0,
            target_white: 1.0,
        }
    }
}

/// Values entering the Levels stage (perceptual `c^(1/2.2)`), i.e. after film negative,
/// camera profile, WB/exposure, tonal regions and contrast — every stage *before* Levels in
/// `CompiledRecipe::evaluate_pre_advanced_color_linear` / `develop.wgsl`.
pub fn levels_input_perceptual(raw_rgb: [f32; 3], recipe: &DevelopRecipe) -> [f32; 3] {
    let pre = DevelopRecipe {
        processing_mode: recipe.processing_mode,
        film_negative: recipe.film_negative,
        camera_profile: recipe.camera_profile.clone(),
        profile_strength: recipe.profile_strength,
        wb_preset: recipe.wb_preset,
        temperature: recipe.temperature,
        tint: recipe.tint,
        exposure: recipe.exposure,
        brightness: recipe.brightness,
        contrast: recipe.contrast,
        highlights: recipe.highlights,
        shadows: recipe.shadows,
        whites: recipe.whites,
        blacks: recipe.blacks,
        ..DevelopRecipe::default()
    };
    let lin = pre.compile().evaluate_pre_advanced_color_linear(raw_rgb);
    lin.map(|c| {
        if c.is_finite() {
            c.max(0.0).powf(1.0 / 2.2)
        } else {
            0.0
        }
    })
}

/// Builds a Levels patch from Shadow/Highlight eyedropper picks and Target Levels.
pub fn levels_from_picks(
    recipe: &DevelopRecipe,
    req: &LevelsPickRequest,
) -> Result<LevelsPatch, String> {
    if req.black.is_none() && req.white.is_none() {
        return Err("Provide a black and/or white pick".to_owned());
    }
    let finite = |v: &[f32; 3]| v.iter().all(|c| c.is_finite());
    if req.black.as_ref().is_some_and(|v| !finite(v))
        || req.white.as_ref().is_some_and(|v| !finite(v))
    {
        return Err("Picked samples must be finite".to_owned());
    }
    if !(0.0..=0.5).contains(&req.target_black) || !(0.5..=1.0).contains(&req.target_white) {
        return Err(
            "Target Levels must satisfy 0 ≤ target_black ≤ 0.5 ≤ target_white ≤ 1".to_owned(),
        );
    }
    let black = req.black.map(|c| levels_input_perceptual(c, recipe));
    let white = req.white.map(|c| levels_input_perceptual(c, recipe));
    let set = |v: f32| Some(ScalarOp::Set((v * 10_000.0).round() / 10_000.0));
    const MIN_SPAN: f32 = 0.02;

    match req.channel {
        LevelsPickChannel::Master => {
            let lv = recipe.levels;
            let in_black = black.map_or(lv.in_black, |p| p[0].max(p[1]).max(p[2]).clamp(0.0, 0.95));
            let in_white = white.map_or(lv.in_white, |p| p[0].max(p[1]).max(p[2]).clamp(0.05, 1.0));
            if in_white - in_black < MIN_SPAN {
                return Err(format!(
                    "Picked white ({in_white:.3}) must be brighter than black ({in_black:.3})"
                ));
            }
            Ok(LevelsPatch {
                in_black: black.and(set(in_black)),
                in_white: white.and(set(in_white)),
                out_black: black.and(set(req.target_black)),
                out_white: white.and(set(req.target_white)),
                ..LevelsPatch::default()
            })
        }
        LevelsPickChannel::Rgb => {
            let chans = [recipe.levels.red, recipe.levels.green, recipe.levels.blue];
            let mut patches: [crate::patch::ChannelLevelsPatch; 3] = Default::default();
            for (i, (cur, cp)) in chans.iter().zip(patches.iter_mut()).enumerate() {
                let in_black = black.map_or(cur.in_black, |p| p[i].clamp(0.0, 0.95));
                let in_white = white.map_or(cur.in_white, |p| p[i].clamp(0.05, 1.0));
                if in_white - in_black < MIN_SPAN {
                    return Err(format!(
                        "Channel {}: picked white ({in_white:.3}) must be brighter than black ({in_black:.3})",
                        ["red", "green", "blue"][i]
                    ));
                }
                cp.in_black = black.and(set(in_black));
                cp.in_white = white.and(set(in_white));
                cp.out_black = black.and(set(req.target_black));
                cp.out_white = white.and(set(req.target_white));
            }
            let [r, g, b] = patches;
            Ok(LevelsPatch {
                red: Some(r),
                green: Some(g),
                blue: Some(b),
                ..LevelsPatch::default()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_auto_tool_error_lists_every_tool() {
        let err = parse_auto_tools(&["wb", "nope"]).unwrap_err();
        for tool in AutoTool::ALL {
            assert!(
                err.contains(tool.slug()),
                "{err} is missing {}",
                tool.slug()
            );
        }
    }

    /// Renders an antialiased line drawing (segments in normalised coords) as RGBA16F.
    fn draw(w: u32, h: u32, segs: &[([f32; 2], [f32; 2])]) -> Vec<f16> {
        let mut px = vec![f16::from_f32(0.0); (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let mut d_min = f32::MAX;
                for (a, b) in segs {
                    let a = [a[0] * w as f32, a[1] * h as f32];
                    let b = [b[0] * w as f32, b[1] * h as f32];
                    let ab = [b[0] - a[0], b[1] - a[1]];
                    let ap = [p[0] - a[0], p[1] - a[1]];
                    let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1]))
                        .clamp(0.0, 1.0);
                    let d = (ap[0] - t * ab[0]).hypot(ap[1] - t * ab[1]);
                    d_min = d_min.min(d);
                }
                let v = 0.05 + 0.6 * (1.5 - d_min).clamp(0.0, 1.0);
                let i = ((y * w + x) * 4) as usize;
                for c in 0..3 {
                    px[i + c] = f16::from_f32(v);
                }
                px[i + 3] = f16::from_f32(1.0);
            }
        }
        px
    }

    /// Building-like grid of horizontal & vertical segments rotated CCW by `deg`.
    fn rotated_grid(w: u32, h: u32, deg: f32) -> Vec<f16> {
        let (s, c) = deg.to_radians().sin_cos();
        let aspect = w as f32 / h as f32;
        let rot = |x: f32, y: f32| {
            // Rotate about the centre in pixel-proportional space; visual CCW in y-down coords.
            let (px, py) = ((x - 0.5) * aspect, y - 0.5);
            let (rx, ry) = (px * c + py * s, -px * s + py * c);
            [rx / aspect + 0.5, ry + 0.5]
        };
        let mut segs = Vec::new();
        for i in 0..7 {
            let t = 0.12 + i as f32 * 0.126;
            segs.push((rot(0.1, t), rot(0.9, t)));
            segs.push((rot(t, 0.1), rot(t, 0.9)));
        }
        draw(w, h, &segs)
    }

    #[test]
    fn auto_straighten_recovers_rotation_sign_and_magnitude() {
        let (w, h) = (320, 213);
        for deg in [-7.0_f32, -2.5, 0.0, 3.5, 11.0] {
            let buf = rotated_grid(w, h, deg);
            let img = AnalysisImage {
                width: w,
                height: h,
                rgba16f: &buf,
            };
            let est = auto_straighten(&img, &GeometryParams::default()).expect("estimate");
            assert!(
                (est.straighten_deg - deg).abs() < 0.3,
                "rotated {deg}°: solved {}",
                est.straighten_deg
            );
            assert!(est.confidence > 0.2);
            // Applying the solution leaves no residual tilt in the oriented frame.
            let corrected = GeometryParams {
                straighten_deg: est.straighten_deg,
                ..GeometryParams::default()
            };
            let grid = render_oriented(&img, &corrected);
            let edges = sobel_edges(&grid);
            let mean_dev: f32 = {
                let (sw, sa) = edges.iter().fold((0.0, 0.0), |(sw, sa), e| {
                    let d = fold45(e.angle_deg);
                    if d.abs() < 3.0 {
                        (sw + e.weight, sa + e.weight * d)
                    } else {
                        (sw, sa)
                    }
                });
                sa / f32::max(sw, 1e-6)
            };
            assert!(
                mean_dev.abs() < 0.3,
                "residual {mean_dev}° after correcting {deg}°"
            );
        }
    }

    #[test]
    fn auto_straighten_honours_quarter_turn_and_rejects_textureless() {
        let (w, h) = (320, 213);
        let buf = rotated_grid(w, h, 4.0);
        let img = AnalysisImage {
            width: w,
            height: h,
            rgba16f: &buf,
        };
        let mut geo = GeometryParams {
            rotate_90: 1,
            ..GeometryParams::default()
        };
        let est = auto_straighten(&img, &geo).expect("estimate");
        assert!(
            (est.straighten_deg - 4.0).abs() < 0.3,
            "{}",
            est.straighten_deg
        );
        geo.flip_h = true;
        let est = auto_straighten(&img, &geo).expect("estimate");
        assert!(
            (est.straighten_deg + 4.0).abs() < 0.3,
            "flip mirrors tilt: {}",
            est.straighten_deg
        );

        // Isotropic noise texture (foliage-like): no dominant orientation → no estimate.
        let mut state = 0x9E37_79B9_u32;
        let noise: Vec<f16> = (0..w * h * 4)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                f16::from_f32(0.05 + 0.5 * (state as f32 / u32::MAX as f32))
            })
            .collect();
        let img = AnalysisImage {
            width: w,
            height: h,
            rgba16f: &noise,
        };
        assert!(auto_straighten(&img, &GeometryParams::default()).is_none());

        let flat = vec![f16::from_f32(0.3); (w * h * 4) as usize];
        let img = AnalysisImage {
            width: w,
            height: h,
            rgba16f: &flat,
        };
        assert!(auto_straighten(&img, &GeometryParams::default()).is_none());
        let short = vec![f16::from_f32(0.3); 10];
        let img = AnalysisImage {
            width: w,
            height: h,
            rgba16f: &short,
        };
        assert!(auto_straighten(&img, &GeometryParams::default()).is_none());
    }

    /// Source drawing of a perfect grid as seen through keystone `kv`/`kh`: straight output
    /// lines map to straight source lines under the homography.
    fn keystoned_grid(w: u32, h: u32, kv: f32, kh: f32) -> Vec<f16> {
        let g = GeometryParams {
            keystone_vertical: kv,
            keystone_horizontal: kh,
            ..GeometryParams::default()
        };
        let mut segs = Vec::new();
        for i in 0..7 {
            let t = 0.1 + i as f32 * 0.133;
            segs.push((g.apply_keystone_uv(t, 0.05), g.apply_keystone_uv(t, 0.95)));
            segs.push((g.apply_keystone_uv(0.05, t), g.apply_keystone_uv(0.95, t)));
        }
        draw(w, h, &segs)
    }

    #[test]
    fn auto_keystone_recovers_vertical_and_horizontal_convergence() {
        let (w, h) = (320, 240);
        for (kv, kh) in [(0.45_f32, 0.0_f32), (-0.35, 0.0), (0.0, 0.4), (0.3, -0.25)] {
            let buf = keystoned_grid(w, h, kv, kh);
            let img = AnalysisImage {
                width: w,
                height: h,
                rgba16f: &buf,
            };
            let est =
                auto_keystone(&img, &GeometryParams::default(), true, true).expect("estimate");
            let sv = est.keystone_vertical.unwrap_or(0.0);
            let sh = est.keystone_horizontal.unwrap_or(0.0);
            assert!((sv - kv).abs() < 0.08, "kv {kv}: solved {sv}");
            assert!((sh - kh).abs() < 0.08, "kh {kh}: solved {sh}");
        }
        // Undistorted grid → near-zero corrections.
        let buf = keystoned_grid(w, h, 0.0, 0.0);
        let img = AnalysisImage {
            width: w,
            height: h,
            rgba16f: &buf,
        };
        let est = auto_keystone(&img, &GeometryParams::default(), true, false).expect("est");
        assert!(est.keystone_vertical.expect("v").abs() < 0.05);
        assert!(est.keystone_horizontal.is_none());
    }

    #[test]
    fn settings_parse_toggle_and_mode_resolution() {
        let s = AutoAdjustSettings::from_settings_json(
            r#"{"port": 1, "auto_adjust": {"tools": ["keystone", "wb", "wb"], "levels_clip_bps": 9999}}"#,
        );
        assert_eq!(s.tools, vec![AutoTool::Wb, AutoTool::Keystone]);
        assert_eq!(s.levels_clip_bps, AutoAdjustSettings::MAX_LEVELS_CLIP_BPS);
        assert_eq!(
            AutoAdjustSettings::from_settings_json(r#"{"enabled": true}"#),
            AutoAdjustSettings::default()
        );
        assert_eq!(
            AutoAdjustSettings::from_settings_json("not json"),
            AutoAdjustSettings::default()
        );
        let mut s = AutoAdjustSettings::default();
        assert!(s.toggle(AutoTool::Rotate));
        assert!(!s.toggle(AutoTool::Wb));
        let back = AutoAdjustSettings::from_settings_json(&format!(
            "{{\"auto_adjust\": {}}}",
            s.to_json_compact()
        ));
        assert_eq!(back, s);
        assert!((AutoAdjustSettings::default().levels_clip_fraction() - 0.001).abs() < 1e-7);

        let all = resolve_auto_modes(&["all"], &s.tools).expect("all");
        assert_eq!(all, s.tools);
        let tone = resolve_auto_modes(&["tone", "levels"], &[]).expect("tone");
        assert_eq!(
            tone,
            vec![
                AutoTool::Exposure,
                AutoTool::Hdr,
                AutoTool::Contrast,
                AutoTool::Levels
            ]
        );
        assert!(resolve_auto_modes(&["bogus"], &[]).is_err());
        assert_eq!(
            parse_auto_tools(&["straighten", "white_balance"]).expect("aliases"),
            vec![AutoTool::Wb, AutoTool::Rotate]
        );
    }

    #[test]
    fn run_auto_tools_matches_legacy_auto_and_builds_geometry_patch() {
        let proxy: Vec<[f32; 3]> = (0..4000)
            .map(|i| {
                let v = 0.02 + (i % 97) as f32 / 120.0;
                [v * 1.1, v, v * 0.9]
            })
            .collect();
        let recipe = DevelopRecipe::default();
        let settings = AutoAdjustSettings::default();
        let out = run_auto_tools(&AutoTool::DEFAULT_TOOLS, &proxy, None, &recipe, &settings);
        let mut via_patch = recipe.clone();
        out.patch.apply_to(&mut via_patch, None).expect("apply");
        let (t, ti) = auto_white_balance(&proxy);
        let (e, c, hi, sh) = auto_exposure_and_tone(&proxy);
        assert_eq!((via_patch.temperature, via_patch.tint), (t, ti));
        assert_eq!(
            (
                via_patch.exposure,
                via_patch.contrast,
                via_patch.highlights,
                via_patch.shadows
            ),
            (e, c, hi, sh)
        );
        assert_eq!(via_patch.levels, crate::auto_levels(&proxy));
        assert!(out.patch.geometry.is_none());

        // Geometry tools without an analysis image are reported as skipped, not silently ok.
        let out = run_auto_tools(&[AutoTool::Rotate], &proxy, None, &recipe, &settings);
        assert!(out.applied.is_empty());
        assert_eq!(out.skipped.len(), 1);

        let (w, h) = (320, 213);
        let buf = rotated_grid(w, h, -3.0);
        let img = AnalysisImage {
            width: w,
            height: h,
            rgba16f: &buf,
        };
        let out = run_auto_tools(
            &[AutoTool::Rotate, AutoTool::Keystone],
            &proxy,
            Some(&img),
            &recipe,
            &settings,
        );
        let mut r = recipe.clone();
        out.patch.apply_to(&mut r, Some([w, h])).expect("apply geo");
        assert!((r.geometry.straighten_deg + 3.0).abs() < 0.3);
        assert!(r.geometry.keystone_vertical.abs() < 0.1);
    }

    #[test]
    fn levels_eyedroppers_map_picks_to_targets() {
        let mut recipe = DevelopRecipe {
            exposure: 0.5,
            ..DevelopRecipe::default()
        };
        let dark = [0.02_f32, 0.025, 0.03];
        let bright = [0.5_f32, 0.45, 0.4];
        let req = LevelsPickRequest {
            black: Some(dark),
            white: Some(bright),
            ..LevelsPickRequest::default()
        };
        let lp = levels_from_picks(&recipe, &req).expect("master");
        let mut r = recipe.clone();
        RecipePatch {
            levels: Some(lp),
            ..RecipePatch::default()
        }
        .apply_to(&mut r, None)
        .expect("apply");
        // Picked pixels land on the targets through the full CPU pipeline's Levels stage.
        let compiled = r.compile();
        let lv_in_black = levels_input_perceptual(dark, &recipe);
        assert!(
            (r.levels.in_black - lv_in_black[2]).abs() < 1e-3,
            "max channel used"
        );
        let out_dark = compiled.evaluate_pre_advanced_color_linear(dark);
        assert!(
            out_dark.iter().all(|c| *c < 1e-4),
            "black pick → black: {out_dark:?}"
        );
        let out_bright = compiled.evaluate_pre_advanced_color_linear(bright);
        let max_c = out_bright[0].max(out_bright[1]).max(out_bright[2]);
        assert!(
            (max_c.powf(1.0 / 2.2) - 1.0).abs() < 2e-3,
            "white pick → white: {out_bright:?}"
        );

        // Per-channel picks neutralise the picked highlight; Target Levels shift outputs.
        let req = LevelsPickRequest {
            white: Some(bright),
            channel: LevelsPickChannel::Rgb,
            target_white: 0.9,
            ..LevelsPickRequest::default()
        };
        let lp = levels_from_picks(&recipe, &req).expect("rgb");
        RecipePatch {
            levels: Some(lp),
            ..RecipePatch::default()
        }
        .apply_to(&mut recipe, None)
        .expect("apply rgb");
        let out = recipe.compile().evaluate_pre_advanced_color_linear(bright);
        for c in out {
            assert!(
                (c.powf(1.0 / 2.2) - 0.9).abs() < 2e-3,
                "neutral 0.9 target: {out:?}"
            );
        }

        // Validation: inverted picks, bad targets, NaN, empty.
        let bad = LevelsPickRequest {
            black: Some(bright),
            white: Some(dark),
            ..LevelsPickRequest::default()
        };
        assert!(levels_from_picks(&DevelopRecipe::default(), &bad).is_err());
        let bad = LevelsPickRequest {
            white: Some(bright),
            target_white: 0.2,
            ..LevelsPickRequest::default()
        };
        assert!(levels_from_picks(&DevelopRecipe::default(), &bad).is_err());
        let bad = LevelsPickRequest {
            white: Some([f32::NAN; 3]),
            ..LevelsPickRequest::default()
        };
        assert!(levels_from_picks(&DevelopRecipe::default(), &bad).is_err());
        assert!(
            levels_from_picks(&DevelopRecipe::default(), &LevelsPickRequest::default()).is_err()
        );
    }
}
