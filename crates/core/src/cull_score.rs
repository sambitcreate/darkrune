//! AI-assisted culling scores (Capture One "AI Assisted Review" style), shared by the GUI
//! browser badges, `dr cull --score`, and MCP `darkrune_cull_assist`.
//!
//! Everything here is pure, deterministic CPU math on a fixed-size display-referred (sRGB
//! encoded) preview so scores are comparable across photos regardless of source resolution:
//!
//! - **Sharpness** — variance of the 4-neighbour Laplacian on luma, measured globally *and*
//!   per 32 px tile; the headline score uses the mean of the sharpest 10% of tiles so shallow
//!   depth-of-field portraits (sharp subject, creamy background) are not penalised.
//! - **Subject sharpness** — the same metric restricted to a subject region (Apple Vision face
//!   boxes when available).
//! - **Motion-blur hint** — structure-tensor coherence: a soft frame whose remaining gradients
//!   all point one way was most likely smeared by camera/subject motion.
//! - **Exposure flags** — % of clipped highlights / crushed shadows.
//! - **Eyes closed** — eye aspect ratio (EAR) of face-landmark eye contours.

use serde::{Deserialize, Serialize};

/// Long edge (px) of the preview every score is computed on.
pub const SCORE_EDGE: u32 = 768;
/// Tile edge (px, at [`SCORE_EDGE`]) for the peak-focus metric.
pub const FOCUS_TILE: usize = 32;
/// Laplacian variance (luma in `0..=1`) that maps to a sharpness score of ~63: twice the classic
/// OpenCV "variance of Laplacian = 100" 8-bit cut-off, because the fixed 768 px analysis preview
/// is already downscaled (which raises per-pixel detail of real photos).
pub const LAPLACIAN_REF: f32 = 200.0 / (255.0 * 255.0);
/// Default "Auto-reject blurry below" threshold on the 0–100 sharpness score.
pub const DEFAULT_REJECT_THRESHOLD: f32 = 25.0;
/// Scores at or above this are "sharp".
pub const SHARP_MIN: f32 = 45.0;
/// Scores below this are "blurry" (between → "soft").
pub const BLURRY_MAX: f32 = 20.0;
/// Eye aspect ratio below which an eye counts as closed.
pub const EYES_CLOSED_EAR: f32 = 0.2;
/// Structure-tensor coherence above which a soft frame is flagged as motion blur.
pub const MOTION_COHERENCE: f32 = 0.45;
/// Clipped-highlight share (%) that raises the `highlights_clipped` flag.
pub const HIGHLIGHT_CLIP_PCT: f32 = 1.0;
/// Crushed-shadow share (%) that raises the `shadows_clipped` flag.
pub const SHADOW_CLIP_PCT: f32 = 2.0;

/// Coarse sharpness class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharpnessVerdict {
    Sharp,
    Soft,
    Blurry,
}

impl SharpnessVerdict {
    pub fn from_score(score: f32) -> Self {
        if score >= SHARP_MIN {
            Self::Sharp
        } else if score >= BLURRY_MAX {
            Self::Soft
        } else {
            Self::Blurry
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Sharp => "sharp",
            Self::Soft => "soft",
            Self::Blurry => "blur",
        }
    }
}

/// Normalised rectangle (`x, y, w, h` in `0..=1`, top-left origin).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormRect {
    /// Clamps to the unit square; `None` when empty/non-finite.
    pub fn sanitized(self) -> Option<Self> {
        if ![self.x, self.y, self.w, self.h]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        let x0 = self.x.clamp(0.0, 1.0);
        let y0 = self.y.clamp(0.0, 1.0);
        let x1 = (self.x + self.w).clamp(0.0, 1.0);
        let y1 = (self.y + self.h).clamp(0.0, 1.0);
        (x1 - x0 > 1e-4 && y1 - y0 > 1e-4).then_some(Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    /// Smallest rect enclosing all `rects`.
    pub fn union(rects: &[NormRect]) -> Option<Self> {
        let mut it = rects.iter().filter_map(|r| r.sanitized());
        let first = it.next()?;
        let (mut x0, mut y0, mut x1, mut y1) =
            (first.x, first.y, first.x + first.w, first.y + first.h);
        for r in it {
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.x + r.w);
            y1 = y1.max(r.y + r.h);
        }
        Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
        .sanitized()
    }

    /// Grows the rect by `frac` of its size on every side (clamped).
    pub fn expanded(self, frac: f32) -> Self {
        let dx = self.w * frac;
        let dy = self.h * frac;
        Self {
            x: self.x - dx,
            y: self.y - dy,
            w: self.w + 2.0 * dx,
            h: self.h + 2.0 * dy,
        }
        .sanitized()
        .unwrap_or(self)
    }
}

/// Raw focus measurements on a luma plane.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FocusMetrics {
    /// Variance of the Laplacian over the whole region.
    pub laplacian_var: f32,
    /// Mean Laplacian variance of the sharpest 10% of tiles.
    pub peak_tile_var: f32,
    /// Mean squared Sobel gradient magnitude (Tenengrad).
    pub tenengrad: f32,
    /// Structure-tensor coherence `0..=1` (1 = all gradients share one orientation).
    pub coherence: f32,
    /// Dominant gradient orientation in degrees (`0..180`); motion streaks run perpendicular.
    pub gradient_angle_deg: f32,
}

/// Maps a Laplacian variance to a 0–100 score (`100·(1−e^(−v/ref))`).
pub fn sharpness_score(laplacian_var: f32) -> f32 {
    if !laplacian_var.is_finite() || laplacian_var <= 0.0 {
        return 0.0;
    }
    (100.0 * (1.0 - (-laplacian_var / LAPLACIAN_REF).exp())).clamp(0.0, 100.0)
}

/// Rec.709 luma of an sRGB-encoded pixel.
#[inline]
pub fn luma709(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Computes [`FocusMetrics`] on `luma` (`w × h`, values `0..=1`) inside `region` (whole frame
/// when `None`). Returns `None` when the (sub)image is smaller than 8×8.
pub fn focus_metrics(
    luma: &[f32],
    w: usize,
    h: usize,
    region: Option<NormRect>,
) -> Option<FocusMetrics> {
    if w < 8 || h < 8 || luma.len() < w * h {
        return None;
    }
    let (x0, y0, x1, y1) = match region.and_then(NormRect::sanitized) {
        Some(r) => (
            ((r.x * w as f32).floor() as usize).clamp(1, w - 1),
            ((r.y * h as f32).floor() as usize).clamp(1, h - 1),
            (((r.x + r.w) * w as f32).ceil() as usize).clamp(1, w - 1),
            (((r.y + r.h) * h as f32).ceil() as usize).clamp(1, h - 1),
        ),
        None => (1, 1, w - 1, h - 1),
    };
    if x1 < x0 + 6 || y1 < y0 + 6 {
        return None;
    }
    let at = |x: usize, y: usize| {
        let v = luma[y * w + x];
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };

    let tiles_x = (x1 - x0).div_ceil(FOCUS_TILE);
    let tiles_y = (y1 - y0).div_ceil(FOCUS_TILE);
    let mut tile_sum = vec![0.0f64; tiles_x * tiles_y];
    let mut tile_sq = vec![0.0f64; tiles_x * tiles_y];
    let mut tile_n = vec![0u32; tiles_x * tiles_y];

    let (mut sum, mut sq, mut n) = (0.0f64, 0.0f64, 0u64);
    let (mut ten, mut jxx, mut jyy, mut jxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for y in y0..y1 {
        for x in x0..x1 {
            let c = at(x, y);
            let lap = (at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * c) as f64;
            sum += lap;
            sq += lap * lap;
            n += 1;
            let ti = ((y - y0) / FOCUS_TILE) * tiles_x + (x - x0) / FOCUS_TILE;
            tile_sum[ti] += lap;
            tile_sq[ti] += lap * lap;
            tile_n[ti] += 1;

            let gx = (at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2.0 * at(x - 1, y)
                - at(x - 1, y + 1)) as f64
                / 4.0;
            let gy = (at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2.0 * at(x, y - 1)
                - at(x + 1, y - 1)) as f64
                / 4.0;
            ten += gx * gx + gy * gy;
            jxx += gx * gx;
            jyy += gy * gy;
            jxy += gx * gy;
        }
    }
    let nf = n.max(1) as f64;
    let mean = sum / nf;
    let laplacian_var = (sq / nf - mean * mean).max(0.0) as f32;

    let mut tile_vars: Vec<f32> = (0..tile_sum.len())
        .filter(|&i| tile_n[i] >= (FOCUS_TILE * FOCUS_TILE / 4) as u32)
        .map(|i| {
            let tn = tile_n[i] as f64;
            let m = tile_sum[i] / tn;
            (tile_sq[i] / tn - m * m).max(0.0) as f32
        })
        .collect();
    let peak_tile_var = if tile_vars.is_empty() {
        laplacian_var
    } else {
        tile_vars.sort_by(|a, b| b.total_cmp(a));
        let k = tile_vars.len().div_ceil(10).max(1);
        tile_vars[..k].iter().sum::<f32>() / k as f32
    };

    let trace = jxx + jyy;
    let coherence = if trace > 1e-12 {
        (((jxx - jyy).powi(2) + 4.0 * jxy * jxy).sqrt() / trace).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let angle = (0.5 * (2.0 * jxy).atan2(jxx - jyy)).to_degrees() as f32;
    Some(FocusMetrics {
        laplacian_var,
        peak_tile_var,
        tenengrad: (ten / nf) as f32,
        coherence,
        gradient_angle_deg: angle.rem_euclid(180.0),
    })
}

/// Highlight/shadow clipping on sRGB-encoded pixels: `(highlights %, shadows %)`.
pub fn clipping_pct(rgb: &[[f32; 3]]) -> (f32, f32) {
    if rgb.is_empty() {
        return (0.0, 0.0);
    }
    let (mut hi, mut lo) = (0usize, 0usize);
    for p in rgb {
        let mx = p[0].max(p[1]).max(p[2]);
        if mx >= 0.996 {
            hi += 1;
        } else if mx <= 0.008 {
            lo += 1;
        }
    }
    let n = rgb.len() as f32;
    (100.0 * hi as f32 / n, 100.0 * lo as f32 / n)
}

/// Eye aspect ratio of an eye contour: extent across the eye's principal axis divided by its
/// extent along it. Works for any contour of ≥ 4 points (Vision's 6/8-point eye regions or the
/// classic 6-point Soukupová layout). Open eyes are typically `0.25–0.45`, closed `< 0.15`.
pub fn eye_aspect_ratio(points: &[[f32; 2]]) -> Option<f32> {
    let pts: Vec<[f32; 2]> = points
        .iter()
        .copied()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .collect();
    if pts.len() < 4 {
        return None;
    }
    // Principal axis = farthest pair of points (eye corners).
    let (mut best, mut a, mut b) = (0.0f32, 0usize, 0usize);
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            let d = (pts[i][0] - pts[j][0]).hypot(pts[i][1] - pts[j][1]);
            if d > best {
                best = d;
                a = i;
                b = j;
            }
        }
    }
    if best <= 1e-6 {
        return None;
    }
    let ux = (pts[b][0] - pts[a][0]) / best;
    let uy = (pts[b][1] - pts[a][1]) / best;
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in &pts {
        let perp = (p[0] - pts[a][0]) * -uy + (p[1] - pts[a][1]) * ux;
        lo = lo.min(perp);
        hi = hi.max(perp);
    }
    Some(((hi - lo) / best).max(0.0))
}

/// Per-face eye analysis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceEyes {
    /// Face bounding box (normalised, top-left origin).
    pub bbox: NormRect,
    #[serde(default)]
    pub left_ear: Option<f32>,
    #[serde(default)]
    pub right_ear: Option<f32>,
    /// `None` when no eye contour was available.
    #[serde(default)]
    pub eyes_closed: Option<bool>,
    #[serde(default)]
    pub confidence: f32,
}

impl FaceEyes {
    /// Builds a face record from eye contours (either may be missing).
    pub fn from_contours(
        bbox: NormRect,
        left: Option<&[[f32; 2]]>,
        right: Option<&[[f32; 2]]>,
        confidence: f32,
    ) -> Self {
        let left_ear = left.and_then(eye_aspect_ratio);
        let right_ear = right.and_then(eye_aspect_ratio);
        Self {
            bbox,
            left_ear,
            right_ear,
            eyes_closed: eyes_closed(left_ear, right_ear),
            confidence: if confidence.is_finite() {
                confidence.clamp(0.0, 1.0)
            } else {
                0.0
            },
        }
    }
}

/// Closed when the mean EAR of the available eyes is below [`EYES_CLOSED_EAR`].
pub fn eyes_closed(left: Option<f32>, right: Option<f32>) -> Option<bool> {
    let ears: Vec<f32> = [left, right].into_iter().flatten().collect();
    if ears.is_empty() {
        return None;
    }
    Some(ears.iter().sum::<f32>() / (ears.len() as f32) < EYES_CLOSED_EAR)
}

/// Face detection availability for a score.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FaceDetection {
    /// Detector ran (zero or more faces).
    Ok,
    /// No face detector on this platform/OS (non-macOS or pre-Vision).
    #[default]
    Unavailable,
    /// Detector failed at runtime.
    Error,
}

/// Exposure problem flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExposureFlag {
    HighlightsClipped,
    ShadowsClipped,
}

/// Full AI-review score for one photo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CullScore {
    /// Headline 0–100 focus score (peak-tile Laplacian variance).
    pub sharpness: f32,
    /// 0–100 score from the whole-frame Laplacian variance.
    pub global_sharpness: f32,
    /// 0–100 focus score inside the subject region (faces), when available.
    #[serde(default)]
    pub subject_sharpness: Option<f32>,
    #[serde(default)]
    pub subject_source: Option<String>,
    pub verdict: SharpnessVerdict,
    pub motion_blur: bool,
    pub coherence: f32,
    #[serde(default)]
    pub motion_angle_deg: Option<f32>,
    pub highlights_clipped_pct: f32,
    pub shadows_clipped_pct: f32,
    #[serde(default)]
    pub exposure_flags: Vec<ExposureFlag>,
    #[serde(default)]
    pub face_detection: FaceDetection,
    #[serde(default)]
    pub faces: Vec<FaceEyes>,
    /// `Some(true)` when any detected face has closed eyes.
    #[serde(default)]
    pub eyes_closed: Option<bool>,
}

impl CullScore {
    /// Score used for sorting / auto-reject: subject sharpness when known, else headline.
    pub fn effective_sharpness(&self) -> f32 {
        self.subject_sharpness.unwrap_or(self.sharpness)
    }

    /// Short badges for browser cards (`blur`, `soft`, `motion`, `eyes closed`, `clipped`).
    pub fn badges(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        match SharpnessVerdict::from_score(self.effective_sharpness()) {
            SharpnessVerdict::Blurry => out.push("blur"),
            SharpnessVerdict::Soft => out.push("soft"),
            SharpnessVerdict::Sharp => {}
        }
        if self.motion_blur {
            out.push("motion");
        }
        if self.eyes_closed == Some(true) {
            out.push("eyes closed");
        }
        if !self.exposure_flags.is_empty() {
            out.push("clipped");
        }
        out
    }

    /// `true` when this frame should be auto-rejected at `threshold` (0–100).
    pub fn should_reject(&self, threshold: f32, include_eyes_closed: bool) -> bool {
        self.effective_sharpness() < threshold
            || (include_eyes_closed && self.eyes_closed == Some(true))
    }
}

/// Scores a display-referred (sRGB-encoded `0..=1`) RGB preview of size `w × h` (ideally
/// [`SCORE_EDGE`] long edge). `faces` come from a platform detector (`face_detection`).
pub fn score_preview(
    rgb: &[[f32; 3]],
    w: usize,
    h: usize,
    faces: Vec<FaceEyes>,
    face_detection: FaceDetection,
) -> Option<CullScore> {
    if rgb.len() < w * h {
        return None;
    }
    let luma: Vec<f32> = rgb[..w * h].iter().map(|&p| luma709(p)).collect();
    let m = focus_metrics(&luma, w, h, None)?;
    let sharpness = sharpness_score(m.peak_tile_var);
    let global_sharpness = sharpness_score(m.laplacian_var);
    let face_rects: Vec<NormRect> = faces.iter().map(|f| f.bbox).collect();
    let subject = NormRect::union(&face_rects)
        .map(|r| r.expanded(0.1))
        .and_then(|r| focus_metrics(&luma, w, h, Some(r)))
        .map(|fm| sharpness_score(fm.peak_tile_var));
    let effective = subject.unwrap_or(sharpness);
    let verdict = SharpnessVerdict::from_score(effective);
    let motion_blur = verdict != SharpnessVerdict::Sharp && m.coherence >= MOTION_COHERENCE;
    let (hi, lo) = clipping_pct(&rgb[..w * h]);
    let mut exposure_flags = Vec::new();
    if hi >= HIGHLIGHT_CLIP_PCT {
        exposure_flags.push(ExposureFlag::HighlightsClipped);
    }
    if lo >= SHADOW_CLIP_PCT {
        exposure_flags.push(ExposureFlag::ShadowsClipped);
    }
    let eyes = if faces.iter().any(|f| f.eyes_closed == Some(true)) {
        Some(true)
    } else if faces.iter().any(|f| f.eyes_closed == Some(false)) {
        Some(false)
    } else {
        None
    };
    let round = |v: f32| (v * 10.0).round() / 10.0;
    Some(CullScore {
        sharpness: round(sharpness),
        global_sharpness: round(global_sharpness),
        subject_sharpness: subject.map(round),
        subject_source: subject.map(|_| "face".to_owned()),
        verdict,
        motion_blur,
        coherence: (m.coherence * 1000.0).round() / 1000.0,
        // Motion streaks run perpendicular to the dominant gradient orientation.
        motion_angle_deg: motion_blur.then(|| round((m.gradient_angle_deg + 90.0) % 180.0)),
        highlights_clipped_pct: (hi * 100.0).round() / 100.0,
        shadows_clipped_pct: (lo * 100.0).round() / 100.0,
        exposure_flags,
        face_detection,
        faces,
        eyes_closed: eyes,
    })
}

/// Indices of `scores` sorted by effective sharpness (descending; `None` scores last).
pub fn sort_by_sharpness(scores: &[Option<&CullScore>]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..scores.len()).collect();
    idx.sort_by(|&a, &b| {
        let sa = scores[a].map(CullScore::effective_sharpness);
        let sb = scores[b].map(CullScore::effective_sharpness);
        match (sa, sb) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
    idx
}

/// Validates an auto-reject threshold (`0..=100`).
pub fn validate_threshold(t: f32) -> Result<f32, String> {
    if t.is_finite() && (0.0..=100.0).contains(&t) {
        Ok(t)
    } else {
        Err(format!("threshold must be within 0..=100 (got {t})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-random texture in `0.45..=0.55` (natural-image contrast).
    fn noise(w: usize, h: usize, seed: u32) -> Vec<f32> {
        let mut s = seed.wrapping_mul(2654435761).max(1);
        (0..w * h)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                0.45 + 0.1 * (s % 1000) as f32 / 1000.0
            })
            .collect()
    }

    fn box_blur(src: &[f32], w: usize, h: usize, r: isize, horizontal_only: bool) -> Vec<f32> {
        let mut out = vec![0.0; w * h];
        for y in 0..h as isize {
            for x in 0..w as isize {
                let (mut s, mut n) = (0.0, 0.0);
                for d in -r..=r {
                    for e in if horizontal_only { 0..=0 } else { -r..=r } {
                        let xx = (x + d).clamp(0, w as isize - 1) as usize;
                        let yy = (y + e).clamp(0, h as isize - 1) as usize;
                        s += src[yy * w + xx];
                        n += 1.0;
                    }
                }
                out[y as usize * w + x as usize] = s / n;
            }
        }
        out
    }

    fn to_rgb(l: &[f32]) -> Vec<[f32; 3]> {
        l.iter().map(|&v| [v, v, v]).collect()
    }

    #[test]
    fn sharp_texture_outscores_blurred_copy() {
        let (w, h) = (192, 128);
        let sharp = noise(w, h, 7);
        let blurred = box_blur(&sharp, w, h, 3, false);
        let a = score_preview(&to_rgb(&sharp), w, h, vec![], FaceDetection::Unavailable).unwrap();
        let b = score_preview(&to_rgb(&blurred), w, h, vec![], FaceDetection::Unavailable).unwrap();
        assert!(a.sharpness > 90.0, "sharp {}", a.sharpness);
        assert!(b.sharpness < a.sharpness * 0.5, "blur {}", b.sharpness);
        assert_eq!(a.verdict, SharpnessVerdict::Sharp);
        assert_ne!(b.verdict, SharpnessVerdict::Sharp);
        assert!(a.badges().is_empty());
    }

    #[test]
    fn flat_frame_is_blurry_and_peak_tiles_reward_shallow_dof() {
        let (w, h) = (192, 128);
        let flat = vec![0.5; w * h];
        let s = score_preview(&to_rgb(&flat), w, h, vec![], FaceDetection::Unavailable).unwrap();
        assert_eq!(s.verdict, SharpnessVerdict::Blurry);
        assert!(s.badges().contains(&"blur"));
        assert!(s.should_reject(DEFAULT_REJECT_THRESHOLD, false));

        // Sharp subject patch on a smooth background: peak-tile score stays high while the
        // global score is diluted.
        let tex = noise(w, h, 3);
        let mut dof = vec![0.5; w * h];
        for y in 40..88 {
            for x in 64..128 {
                dof[y * w + x] = tex[y * w + x];
            }
        }
        let d = score_preview(&to_rgb(&dof), w, h, vec![], FaceDetection::Unavailable).unwrap();
        assert!(d.sharpness > d.global_sharpness);
        assert_eq!(d.verdict, SharpnessVerdict::Sharp);
    }

    #[test]
    fn horizontal_motion_blur_raises_coherence_hint() {
        let (w, h) = (192, 128);
        let tex = box_blur(&noise(w, h, 11), w, h, 1, false);
        let smeared = box_blur(&tex, w, h, 9, true);
        let s = score_preview(&to_rgb(&smeared), w, h, vec![], FaceDetection::Unavailable).unwrap();
        assert!(s.coherence >= MOTION_COHERENCE, "coherence {}", s.coherence);
        assert!(s.motion_blur);
        // Streaks run horizontally (≈ 0° / 180°).
        let a = s.motion_angle_deg.unwrap();
        assert!(!(20.0..=160.0).contains(&a), "angle {a}");
    }

    #[test]
    fn subject_region_sharpness_uses_face_box() {
        let (w, h) = (192, 128);
        let tex = noise(w, h, 5);
        let blurred = box_blur(&tex, w, h, 4, false);
        // Sharp corner region, blurry face region → subject score is low.
        let mut l = blurred.clone();
        for y in 0..40 {
            for x in 0..60 {
                l[y * w + x] = tex[y * w + x];
            }
        }
        let face = FaceEyes::from_contours(
            NormRect {
                x: 0.55,
                y: 0.5,
                w: 0.3,
                h: 0.4,
            },
            None,
            None,
            0.9,
        );
        let s = score_preview(&to_rgb(&l), w, h, vec![face], FaceDetection::Ok).unwrap();
        assert!(s.sharpness > 60.0);
        let subj = s.subject_sharpness.unwrap();
        assert!(
            subj < s.sharpness * 0.5,
            "subject {subj} vs {}",
            s.sharpness
        );
        assert_eq!(s.subject_source.as_deref(), Some("face"));
        assert!((s.effective_sharpness() - subj).abs() < 1e-6);
    }

    fn ellipse(cx: f32, cy: f32, a: f32, b: f32, n: usize, rot: f32) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let t = i as f32 / n as f32 * std::f32::consts::TAU;
                let (x, y) = (a * t.cos(), b * t.sin());
                [
                    cx + x * rot.cos() - y * rot.sin(),
                    cy + x * rot.sin() + y * rot.cos(),
                ]
            })
            .collect()
    }

    #[test]
    fn eye_aspect_ratio_on_synthetic_landmarks() {
        let open = ellipse(0.3, 0.4, 0.05, 0.018, 8, 0.0);
        let closed = ellipse(0.3, 0.4, 0.05, 0.003, 8, 0.0);
        let ear_open = eye_aspect_ratio(&open).unwrap();
        let ear_closed = eye_aspect_ratio(&closed).unwrap();
        assert!((ear_open - 0.36).abs() < 0.03, "open {ear_open}");
        assert!(ear_closed < 0.08, "closed {ear_closed}");
        // Rotation (tilted head) and point count invariance.
        let tilted = ellipse(0.6, 0.2, 0.05, 0.018, 6, 0.6);
        assert!((eye_aspect_ratio(&tilted).unwrap() - ear_open).abs() < 0.05);
        // Classic 6-point Soukupová layout.
        let six = [
            [0.0, 0.0],
            [1.0, -0.35],
            [2.0, -0.35],
            [3.0, 0.0],
            [2.0, 0.35],
            [1.0, 0.35],
        ];
        assert!((eye_aspect_ratio(&six).unwrap() - 0.7 / 3.0).abs() < 1e-5);
        assert_eq!(eye_aspect_ratio(&open[..3]), None);
        assert_eq!(eye_aspect_ratio(&[[0.1, 0.1]; 6]), None);
        assert_eq!(eye_aspect_ratio(&[[f32::NAN, 0.0]; 6]), None);

        assert_eq!(eyes_closed(Some(ear_open), Some(ear_open)), Some(false));
        assert_eq!(eyes_closed(Some(ear_closed), Some(ear_closed)), Some(true));
        assert_eq!(eyes_closed(None, Some(ear_closed)), Some(true));
        assert_eq!(eyes_closed(None, None), None);

        let bbox = NormRect {
            x: 0.2,
            y: 0.2,
            w: 0.3,
            h: 0.4,
        };
        let f = FaceEyes::from_contours(bbox, Some(&closed), Some(&closed), 2.0);
        assert_eq!(f.eyes_closed, Some(true));
        assert_eq!(f.confidence, 1.0);
        let (w, h) = (64, 64);
        let s = score_preview(&to_rgb(&noise(w, h, 1)), w, h, vec![f], FaceDetection::Ok).unwrap();
        assert_eq!(s.eyes_closed, Some(true));
        assert!(s.badges().contains(&"eyes closed"));
        assert!(s.should_reject(0.0, true));
        assert!(!s.should_reject(0.0, false));
    }

    #[test]
    fn clipping_flags_and_sorting() {
        let (w, h) = (64, 64);
        let mut rgb = to_rgb(&noise(w, h, 9));
        for p in rgb.iter_mut().take(w * 4) {
            *p = [1.0, 1.0, 1.0];
        }
        let s = score_preview(&rgb, w, h, vec![], FaceDetection::Unavailable).unwrap();
        assert!(s.highlights_clipped_pct >= 6.0);
        assert!(s.exposure_flags.contains(&ExposureFlag::HighlightsClipped));
        let flat =
            score_preview(&to_rgb(&vec![0.5; w * h]), w, h, vec![], FaceDetection::Ok).unwrap();
        let order = sort_by_sharpness(&[Some(&flat), None, Some(&s)]);
        assert_eq!(order, vec![2, 0, 1]);
        assert!(validate_threshold(101.0).is_err());
        assert!(validate_threshold(f32::NAN).is_err());
        assert_eq!(validate_threshold(30.0), Ok(30.0));
        assert!(score_preview(&rgb, w + 1, h, vec![], FaceDetection::Ok).is_none());
        assert!(focus_metrics(&[0.0; 16], 4, 4, None).is_none());
    }

    #[test]
    fn norm_rect_union_and_sanitize() {
        let a = NormRect {
            x: 0.1,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };
        let b = NormRect {
            x: 0.5,
            y: 0.6,
            w: 0.7,
            h: 0.2,
        };
        let u = NormRect::union(&[a, b]).unwrap();
        assert!((u.x - 0.1).abs() < 1e-6 && (u.w - 0.9).abs() < 1e-6);
        assert!(NormRect { x: f32::NAN, ..a }.sanitized().is_none());
        assert!(NormRect::union(&[]).is_none());
    }
}
