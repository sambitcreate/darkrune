//! UI/GPU-agnostic Capture One "Process Recipe" output options shared by the export engine
//! (`rune-editor-decode`), `rd export` / `rd batch`, MCP, and the GUI Export view:
//!
//! - [`OutputScale`]: Fixed %, Width, Height, Long Edge, Short Edge, and Dimensions (fit box)
//!   scaling, never upscaling unless explicitly allowed.
//! - [`OutputSharpenMode`] + [`print_sharpen_sigma_px`]: Off / Screen / Print output sharpening
//!   where Print derives its radius from the viewing distance and print resolution.
//! - [`WatermarkPosition`]: shared anchor for text and image watermarks.
//! - [`ImageWatermark`]: PNG/JPEG logo watermark (path, scale, opacity, anchor + X/Y offset).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Largest output edge (pixels) any scaling mode may produce.
pub const MAX_OUTPUT_EDGE: u32 = 32_768;
/// Largest output pixel count any scaling mode may produce when upscaling.
pub const MAX_UPSCALE_PIXELS: u64 = 200_000_000;
/// Maximum upscale factor (`400%`).
pub const MAX_UPSCALE_FACTOR: f64 = 4.0;

/// Capture One-style output scaling mode for exported files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OutputScale {
    /// Keep the developed (cropped) size; the legacy `max_edge` cap still applies.
    #[default]
    Original,
    /// Fixed percentage of the cropped size (`1..=400`).
    Percent { percent: f32 },
    /// Exact output width in pixels.
    Width { width: u32 },
    /// Exact output height in pixels.
    Height { height: u32 },
    /// Longest edge in pixels.
    LongEdge { pixels: u32 },
    /// Shortest edge in pixels.
    ShortEdge { pixels: u32 },
    /// Fit inside a `width × height` bounding box (aspect preserved).
    Dimensions { width: u32, height: u32 },
}

impl OutputScale {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Percent { .. } => "percent",
            Self::Width { .. } => "width",
            Self::Height { .. } => "height",
            Self::LongEdge { .. } => "long_edge",
            Self::ShortEdge { .. } => "short_edge",
            Self::Dimensions { .. } => "dimensions",
        }
    }

    /// Human-readable summary (e.g. `"Long Edge 2048 px"`).
    pub fn label(self) -> String {
        match self {
            Self::Original => "Original Size".to_owned(),
            Self::Percent { percent } => format!("{percent:.0}%"),
            Self::Width { width } => format!("Width {width} px"),
            Self::Height { height } => format!("Height {height} px"),
            Self::LongEdge { pixels } => format!("Long Edge {pixels} px"),
            Self::ShortEdge { pixels } => format!("Short Edge {pixels} px"),
            Self::Dimensions { width, height } => format!("Fit {width}×{height} px"),
        }
    }

    /// Parses a compact CLI spec: `original`, `50%` / `percent:50`, `width:1200`, `height:800`,
    /// `long:2048` / `long_edge:2048`, `short:1080` / `short_edge:1080`, `1920x1080` /
    /// `dimensions:1920x1080` / `fit:1920x1080`.
    pub fn parse_spec(spec: &str) -> Result<Self, String> {
        let s = spec.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        if s.is_empty() || s == "original" || s == "none" {
            return Ok(Self::Original);
        }
        let parse_u32 = |v: &str| -> Result<u32, String> {
            v.trim()
                .trim_end_matches("px")
                .parse::<u32>()
                .map_err(|_| format!("invalid pixel value '{v}' in resize spec '{spec}'"))
        };
        let parse_dims = |v: &str| -> Result<(u32, u32), String> {
            let (w, h) = v
                .split_once(['x', '*'])
                .ok_or_else(|| format!("expected WxH in resize spec '{spec}'"))?;
            Ok((parse_u32(w)?, parse_u32(h)?))
        };
        let scale = if let Some(p) = s.strip_suffix('%') {
            Self::Percent {
                percent: p
                    .parse::<f32>()
                    .map_err(|_| format!("invalid percent in resize spec '{spec}'"))?,
            }
        } else if let Some((mode, val)) = s.split_once([':', '=']) {
            match mode {
                "percent" | "pct" | "scale" => Self::Percent {
                    percent: val
                        .trim_end_matches('%')
                        .parse::<f32>()
                        .map_err(|_| format!("invalid percent in resize spec '{spec}'"))?,
                },
                "width" | "w" => Self::Width {
                    width: parse_u32(val)?,
                },
                "height" | "h" => Self::Height {
                    height: parse_u32(val)?,
                },
                "long" | "long_edge" | "longedge" => Self::LongEdge {
                    pixels: parse_u32(val)?,
                },
                "short" | "short_edge" | "shortedge" => Self::ShortEdge {
                    pixels: parse_u32(val)?,
                },
                "dimensions" | "dims" | "fit" | "box" => {
                    let (width, height) = parse_dims(val)?;
                    Self::Dimensions { width, height }
                }
                other => {
                    return Err(format!(
                        "unknown resize mode '{other}' (expected original, percent, width, height, long_edge, short_edge, dimensions)"
                    ));
                }
            }
        } else if s.contains('x') {
            let (width, height) = parse_dims(&s)?;
            Self::Dimensions { width, height }
        } else {
            return Err(format!(
                "unrecognized resize spec '{spec}' (e.g. 50%, width:1200, long:2048, 1920x1080)"
            ));
        };
        scale.validated()
    }

    /// Returns `Err` when the mode carries an out-of-range value (`0` pixels, non-finite or
    /// `<1%`/`>400%` percent, or edges above [`MAX_OUTPUT_EDGE`]).
    pub fn validated(self) -> Result<Self, String> {
        let check_px = |v: u32, what: &str| -> Result<(), String> {
            if v == 0 || v > MAX_OUTPUT_EDGE {
                Err(format!(
                    "{what} must be within 1..={MAX_OUTPUT_EDGE} px (got {v})"
                ))
            } else {
                Ok(())
            }
        };
        match self {
            Self::Original => {}
            Self::Percent { percent } => {
                if !percent.is_finite() || !(1.0..=400.0).contains(&percent) {
                    return Err(format!("percent must be within 1..=400 (got {percent})"));
                }
            }
            Self::Width { width } => check_px(width, "width")?,
            Self::Height { height } => check_px(height, "height")?,
            Self::LongEdge { pixels } => check_px(pixels, "long edge")?,
            Self::ShortEdge { pixels } => check_px(pixels, "short edge")?,
            Self::Dimensions { width, height } => {
                check_px(width, "box width")?;
                check_px(height, "box height")?;
            }
        }
        Ok(self)
    }

    /// Resolves the output pixel size for a `src_w × src_h` (cropped) frame.
    ///
    /// The governing edge lands exactly on the requested value, aspect ratio is preserved, and
    /// the result never exceeds the source unless `allow_upscale` (which is itself bounded by
    /// [`MAX_UPSCALE_FACTOR`], [`MAX_OUTPUT_EDGE`], and [`MAX_UPSCALE_PIXELS`]).
    /// Invalid values degrade to the source size rather than panicking.
    pub fn target_size(self, src_w: u32, src_h: u32, allow_upscale: bool) -> (u32, u32) {
        let sw = src_w.max(1);
        let sh = src_h.max(1);
        let Ok(scale) = self.validated() else {
            return (sw, sh);
        };
        let (swf, shf) = (sw as f64, sh as f64);
        let long = swf.max(shf);
        let short = swf.min(shf);
        // (factor, exact governing edge: Some((is_width, px)))
        let (factor, exact): (f64, Option<(bool, u32)>) = match scale {
            Self::Original => return (sw, sh),
            Self::Percent { percent } => (percent as f64 / 100.0, None),
            Self::Width { width } => (width as f64 / swf, Some((true, width))),
            Self::Height { height } => (height as f64 / shf, Some((false, height))),
            Self::LongEdge { pixels } => (pixels as f64 / long, Some((sw >= sh, pixels))),
            Self::ShortEdge { pixels } => (pixels as f64 / short, Some((sw < sh, pixels))),
            Self::Dimensions { width, height } => {
                let fw = width as f64 / swf;
                let fh = height as f64 / shf;
                if fw <= fh {
                    (fw, Some((true, width)))
                } else {
                    (fh, Some((false, height)))
                }
            }
        };

        let mut f = factor;
        let mut exact = exact;
        if f >= 1.0 && !allow_upscale {
            return (sw, sh);
        }
        if f > 1.0 {
            let cap = MAX_UPSCALE_FACTOR
                .min(MAX_OUTPUT_EDGE as f64 / long)
                .min((MAX_UPSCALE_PIXELS as f64 / (swf * shf)).sqrt())
                .max(1.0);
            if f > cap {
                f = cap;
                exact = None;
            }
        }
        let mut w = ((swf * f).round() as u32).max(1);
        let mut h = ((shf * f).round() as u32).max(1);
        if let Some((is_w, px)) = exact {
            if is_w {
                w = px;
            } else {
                h = px;
            }
        }
        if !allow_upscale {
            w = w.min(sw);
            h = h.min(sh);
        }
        (w, h)
    }
}

/// Output sharpening applied after scaling (Capture One `Output Sharpening`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputSharpenMode {
    /// No output sharpening, regardless of `output_sharpen` amount.
    Off,
    /// Fixed 3×3 Gaussian unsharp mask tuned for screens (legacy behavior).
    #[default]
    Screen,
    /// Gaussian unsharp mask whose radius follows the print viewing distance and resolution.
    Print,
}

impl OutputSharpenMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Screen, Self::Print];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Screen => "Screen",
            Self::Print => "Print",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Screen => "screen",
            Self::Print => "print",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "screen" | "web" => Some(Self::Screen),
            "print" => Some(Self::Print),
            _ => None,
        }
    }
}

/// Default print viewing distance in centimetres.
pub const DEFAULT_PRINT_DISTANCE_CM: f32 = 50.0;
/// Default print resolution in pixels per inch.
pub const DEFAULT_PRINT_PPI: u32 = 300;
/// Valid print viewing distance range in centimetres.
pub const PRINT_DISTANCE_RANGE_CM: (f32, f32) = (10.0, 1000.0);
/// Valid print resolution range in pixels per inch.
pub const PRINT_PPI_RANGE: (u32, u32) = (72, 1200);

/// Gaussian sigma (in output pixels) for Print output sharpening.
///
/// The finest detail a viewer resolves at distance `d` is ~1 arc-minute (`d · tan(1′)`). The
/// unsharp-mask sigma is matched to that blur footprint expressed in printed pixels
/// (`25.4 / ppi` mm each), clamped to `0.4..=3.0` px.
pub fn print_sharpen_sigma_px(viewing_distance_cm: f32, ppi: u32) -> f32 {
    let d_cm = if viewing_distance_cm.is_finite() {
        viewing_distance_cm.clamp(PRINT_DISTANCE_RANGE_CM.0, PRINT_DISTANCE_RANGE_CM.1)
    } else {
        DEFAULT_PRINT_DISTANCE_CM
    };
    let ppi = ppi.clamp(PRINT_PPI_RANGE.0, PRINT_PPI_RANGE.1) as f32;
    let acuity_mm = d_cm * 10.0 * (1.0_f32 / 60.0).to_radians().tan();
    let pixel_mm = 25.4 / ppi;
    (0.6 * acuity_mm / pixel_mm).clamp(0.4, 3.0)
}

/// Anchor corner or center placement for exported text and image watermarks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkPosition {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
    Center,
}

impl WatermarkPosition {
    pub const ALL: [Self; 5] = [
        Self::BottomRight,
        Self::BottomLeft,
        Self::TopRight,
        Self::TopLeft,
        Self::Center,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::BottomRight => "Bottom Right",
            Self::BottomLeft => "Bottom Left",
            Self::TopRight => "Top Right",
            Self::TopLeft => "Top Left",
            Self::Center => "Center",
        }
    }

    pub const fn cli_slug(self) -> &'static str {
        match self {
            Self::BottomRight => "bottom_right",
            Self::BottomLeft => "bottom_left",
            Self::TopRight => "top_right",
            Self::TopLeft => "top_left",
            Self::Center => "center",
        }
    }

    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "bottom_right" | "br" => Some(Self::BottomRight),
            "bottom_left" | "bl" => Some(Self::BottomLeft),
            "top_right" | "tr" => Some(Self::TopRight),
            "top_left" | "tl" => Some(Self::TopLeft),
            "center" | "middle" => Some(Self::Center),
            _ => None,
        }
    }
}

const fn default_logo_opacity() -> f32 {
    0.8
}

const fn default_logo_scale() -> f32 {
    15.0
}

/// Image (PNG / JPEG / WebP logo) watermark composited onto exported photographs in
/// premultiplied-alpha linear light.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageWatermark {
    pub enabled: bool,
    /// Path to the logo raster (`.png`, `.jpg`, `.jpeg`, `.webp`); never the source photo.
    pub path: PathBuf,
    /// Opacity in `0.0..=1.0` (default `0.8`).
    #[serde(default = "default_logo_opacity")]
    pub opacity: f32,
    /// Logo long edge as a percentage of the exported image's long edge (`1..=100`, default `15`).
    #[serde(default = "default_logo_scale")]
    pub scale: f32,
    pub position: WatermarkPosition,
    /// Horizontal offset from the anchor as a percentage of output width (`-50..=50`).
    pub offset_x: f32,
    /// Vertical offset from the anchor as a percentage of output height (`-50..=50`).
    pub offset_y: f32,
}

impl Default for ImageWatermark {
    fn default() -> Self {
        Self {
            enabled: false,
            path: PathBuf::new(),
            opacity: default_logo_opacity(),
            scale: default_logo_scale(),
            position: WatermarkPosition::BottomRight,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

impl ImageWatermark {
    pub fn is_active(&self) -> bool {
        self.enabled
            && !self.path.as_os_str().is_empty()
            && self.opacity.is_finite()
            && self.opacity > 1e-4
    }

    /// Clamps every numeric field into its valid range (non-finite values fall back to defaults).
    pub fn sanitized(&self) -> Self {
        let fin = |v: f32, lo: f32, hi: f32, d: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        };
        Self {
            enabled: self.enabled,
            path: self.path.clone(),
            opacity: fin(self.opacity, 0.0, 1.0, default_logo_opacity()),
            scale: fin(self.scale, 1.0, 100.0, default_logo_scale()),
            position: self.position,
            offset_x: fin(self.offset_x, -50.0, 50.0, 0.0),
            offset_y: fin(self.offset_y, -50.0, 50.0, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_watermark_defaults_and_sanitizes() {
        let wm: ImageWatermark =
            serde_json::from_str(r#"{"enabled":true,"path":"logo.png"}"#).unwrap();
        assert!(wm.is_active());
        assert_eq!(wm.opacity, 0.8);
        assert_eq!(wm.scale, 15.0);
        let s = ImageWatermark {
            opacity: 7.0,
            scale: f32::NAN,
            offset_x: -400.0,
            ..wm
        }
        .sanitized();
        assert_eq!((s.opacity, s.scale, s.offset_x), (1.0, 15.0, -50.0));
        assert!(!ImageWatermark::default().is_active());
    }

    #[test]
    fn scaling_modes_hit_governing_edge_exactly() {
        let (w, h) = (6000, 4000);
        assert_eq!(OutputScale::Original.target_size(w, h, false), (6000, 4000));
        assert_eq!(
            OutputScale::Percent { percent: 50.0 }.target_size(w, h, false),
            (3000, 2000)
        );
        assert_eq!(
            OutputScale::Width { width: 1200 }.target_size(w, h, false),
            (1200, 800)
        );
        assert_eq!(
            OutputScale::Height { height: 1000 }.target_size(w, h, false),
            (1500, 1000)
        );
        assert_eq!(
            OutputScale::LongEdge { pixels: 2048 }.target_size(w, h, false),
            (2048, 1365)
        );
        assert_eq!(
            OutputScale::LongEdge { pixels: 2048 }.target_size(h, w, false),
            (1365, 2048)
        );
        assert_eq!(
            OutputScale::ShortEdge { pixels: 1080 }.target_size(w, h, false),
            (1620, 1080)
        );
        // Fit box: height-limited for a landscape frame inside a 1920×1080 box.
        assert_eq!(
            OutputScale::Dimensions {
                width: 1920,
                height: 1080
            }
            .target_size(w, h, false),
            (1620, 1080)
        );
        assert_eq!(
            OutputScale::Dimensions {
                width: 1000,
                height: 5000
            }
            .target_size(w, h, false),
            (1000, 667)
        );
    }

    #[test]
    fn never_upscales_unless_allowed_and_bounded() {
        let s = OutputScale::Width { width: 4000 };
        assert_eq!(s.target_size(1000, 500, false), (1000, 500));
        assert_eq!(s.target_size(1000, 500, true), (4000, 2000));
        // 10× request is capped at 4× when upscaling is allowed.
        assert_eq!(
            OutputScale::Width { width: 10_000 }.target_size(1000, 500, true),
            (4000, 2000)
        );
        assert_eq!(
            OutputScale::Percent { percent: 200.0 }.target_size(100, 50, false),
            (100, 50)
        );
        assert_eq!(
            OutputScale::Percent { percent: 200.0 }.target_size(100, 50, true),
            (200, 100)
        );
        // Huge sources never exceed the pixel budget.
        let (w, h) = OutputScale::Percent { percent: 400.0 }.target_size(10_000, 8_000, true);
        assert!(
            w as u64 * h as u64 <= MAX_UPSCALE_PIXELS + 20_000,
            "{w}x{h}"
        );
        assert!(w <= MAX_OUTPUT_EDGE && h <= MAX_OUTPUT_EDGE);
        // Invalid values degrade to the source size.
        assert_eq!(
            OutputScale::Width { width: 0 }.target_size(640, 480, false),
            (640, 480)
        );
        assert_eq!(
            OutputScale::Percent { percent: f32::NAN }.target_size(640, 480, true),
            (640, 480)
        );
    }

    #[test]
    fn parse_spec_accepts_cli_shorthands_and_rejects_garbage() {
        assert_eq!(
            OutputScale::parse_spec("50%").unwrap(),
            OutputScale::Percent { percent: 50.0 }
        );
        assert_eq!(
            OutputScale::parse_spec("width:1200").unwrap(),
            OutputScale::Width { width: 1200 }
        );
        assert_eq!(
            OutputScale::parse_spec("long-edge=2048px").unwrap(),
            OutputScale::LongEdge { pixels: 2048 }
        );
        assert_eq!(
            OutputScale::parse_spec("short:1080").unwrap(),
            OutputScale::ShortEdge { pixels: 1080 }
        );
        assert_eq!(
            OutputScale::parse_spec("1920x1080").unwrap(),
            OutputScale::Dimensions {
                width: 1920,
                height: 1080
            }
        );
        assert_eq!(
            OutputScale::parse_spec("original").unwrap(),
            OutputScale::Original
        );
        for bad in [
            "width:0",
            "percent:0",
            "500%",
            "long:99999999",
            "banana",
            "fit:12",
        ] {
            assert!(OutputScale::parse_spec(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn output_scale_serde_is_tagged_and_defaults_to_original() {
        let json = serde_json::to_string(&OutputScale::Width { width: 900 }).unwrap();
        assert_eq!(json, r#"{"mode":"width","width":900}"#);
        let back: OutputScale =
            serde_json::from_str(r#"{"mode":"dimensions","width":10,"height":20}"#).unwrap();
        assert_eq!(
            back,
            OutputScale::Dimensions {
                width: 10,
                height: 20
            }
        );
        let orig: OutputScale = serde_json::from_str(r#"{"mode":"original"}"#).unwrap();
        assert_eq!(orig, OutputScale::Original);
    }

    #[test]
    fn print_sigma_grows_with_distance_and_shrinks_with_ppi() {
        let near = print_sharpen_sigma_px(25.0, 300);
        let mid = print_sharpen_sigma_px(50.0, 300);
        let far = print_sharpen_sigma_px(150.0, 300);
        assert!(near < mid && mid < far, "{near} {mid} {far}");
        assert!(
            (mid - 1.03).abs() < 0.05,
            "50 cm @ 300 ppi ≈ 1 px sigma, got {mid}"
        );
        assert!(print_sharpen_sigma_px(50.0, 150) < mid);
        assert!(print_sharpen_sigma_px(f32::NAN, 300) > 0.0);
        assert_eq!(print_sharpen_sigma_px(100_000.0, 72), 3.0);
        assert_eq!(print_sharpen_sigma_px(1.0, 72), 0.4);
    }
}
