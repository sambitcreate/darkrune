//! Soft proofing (Capture One **View → Proof Profile** parity) — CPU reference implementation.
//!
//! Soft proofing is a **viewer-only simulation**: it never changes the develop recipe or any
//! export. The GPU viewport applies the exact same math as a final stage in
//! `shaders/develop.wgsl` (`apply_soft_proof`, gated by `DevelopUniforms::soft_proof`), and
//! `dr preview --proof` / MCP `darkrune_preview_photo` `proof` render it through the shared CPU
//! export path (`darkrune_decode::soft_proof_export`). GPU ↔ CPU parity is pinned by
//! `soft_proof_gpu_matches_cpu_reference` in `crates/engine`.
//!
//! Input is the **display-referred linear sRGB** viewer colour (post film-curve tonemap).
//!
//! * **RGB proofs (`srgb`, `display-p3`, `adobe-rgb`)** — convert to the proof space's linear
//!   primaries (the same matrices as the wave-1 ICC/export path, unclamped), flag channels that
//!   leave `[0, 1]` as out of gamut, clip, and convert back. Because the film curve already
//!   bounds the develop output to the sRGB cube, these proofs are an identity for in-gamut
//!   colours on an sRGB display; the gamut warning flags anything that would clip.
//! * **CMYK proof (`cmyk`)** — a *naive, device-independent* print simulation (not an ICC press
//!   profile): full-GCR CMYK separation (`crate::cmyk`), a **total area coverage (ink) limit**,
//!   an impure-ink separation solve, then re-synthesis with impure ink absorptions, a maximum black density and an off-white paper
//!   so paper contrast and saturated-colour gamut loss become visible. The gamut warning flags
//!   pixels whose paper-relative colour moves by more than [`CMYK_GAMUT_TOLERANCE`] or whose ink
//!   coverage had to be limited. Neutrals separate to pure K and never warn.

use serde::{Deserialize, Serialize};

/// Proof target simulated by the viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProofProfile {
    /// Soft proofing disabled (viewer shows the unproofed develop output).
    #[default]
    Off,
    /// sRGB IEC 61966-2.1 output.
    Srgb,
    /// Display P3 output.
    DisplayP3,
    /// Adobe RGB (1998) output.
    AdobeRgb,
    /// Naive CMYK print simulation (full GCR + ink limit + paper/ink model).
    Cmyk,
}

impl ProofProfile {
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Srgb,
        Self::DisplayP3,
        Self::AdobeRgb,
        Self::Cmyk,
    ];

    /// Canonical CLI / MCP slug.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Srgb => "srgb",
            Self::DisplayP3 => "display-p3",
            Self::AdobeRgb => "adobe-rgb",
            Self::Cmyk => "cmyk",
        }
    }

    /// Compact badge label.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Srgb => "sRGB",
            Self::DisplayP3 => "P3",
            Self::AdobeRgb => "Adobe",
            Self::Cmyk => "CMYK",
        }
    }

    /// Human label for menus and pickers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Srgb => "sRGB",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb => "Adobe RGB (1998)",
            Self::Cmyk => "CMYK (naive print)",
        }
    }

    /// Parses a slug (case-insensitive; accepts `p3`, `adobe`, `adobergb`, `none` aliases).
    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "off" | "none" => Some(Self::Off),
            "srgb" => Some(Self::Srgb),
            "display-p3" | "p3" | "displayp3" => Some(Self::DisplayP3),
            "adobe-rgb" | "adobe" | "adobergb" | "adobe-rgb-1998" => Some(Self::AdobeRgb),
            "cmyk" | "print" => Some(Self::Cmyk),
            _ => None,
        }
    }

    /// Uniform selector (`0` = off … `4` = CMYK), shared with `develop.wgsl`.
    pub fn code(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Srgb => 1,
            Self::DisplayP3 => 2,
            Self::AdobeRgb => 3,
            Self::Cmyk => 4,
        }
    }
}

/// Default CMYK total ink limit in percent (uncoated-stock style; full-GCR separations of
/// dark saturated colours reach ~250%).
pub const DEFAULT_INK_LIMIT_PCT: f32 = 240.0;
/// Allowed ink-limit range in percent.
pub const INK_LIMIT_RANGE_PCT: (f32, f32) = (150.0, 400.0);
/// Paper-relative per-channel deviation (encoded sRGB) above which a CMYK pixel is out of gamut.
pub const CMYK_GAMUT_TOLERANCE: f32 = 0.04;
/// Fixed Jacobi iterations of the impure-ink separation solve (GPU uses the same count).
pub const SEPARATION_ITERATIONS: usize = 6;
/// Simulated paper white (encoded sRGB, slightly warm).
pub const PAPER_WHITE: [f32; 3] = [0.955, 0.950, 0.925];
/// Maximum black density: 100% K reflects `1 − KD` of the paper.
pub const BLACK_DENSITY: f32 = 0.90;
/// Impure ink absorption per channel `[R, G, B]` for cyan, magenta and yellow.
pub const INK_ABSORPTION: [[f32; 3]; 3] = [
    [0.95, 0.22, 0.06], // cyan
    [0.08, 0.92, 0.30], // magenta
    [0.02, 0.06, 0.90], // yellow
];
/// Linear sRGB colour of the gamut-warning overlay (vivid magenta).
pub const GAMUT_WARNING_COLOR: [f32; 3] = [0.80, 0.02, 0.62];
/// Overlay mix strength for gamut-warning pixels.
pub const GAMUT_WARNING_MIX: f32 = 0.85;
/// Out-of-gamut tolerance for RGB proofs (linear, per channel).
pub const RGB_GAMUT_EPS: f32 = 1e-3;

/// Linear sRGB → linear Display P3 (same matrix as `darkrune_decode::linear_srgb_to_display_p3`).
pub const SRGB_TO_P3: [[f32; 3]; 3] = [
    [0.822_462, 0.177_538, 0.0],
    [0.033_194_2, 0.966_805_8, 0.0],
    [0.017_082_6, 0.072_397_4, 0.910_520],
];
/// Inverse of [`SRGB_TO_P3`].
pub const P3_TO_SRGB: [[f32; 3]; 3] = [
    [1.224_940_1, -0.224_940_1, 0.0],
    [-0.042_056_95, 1.042_056_9, 0.0],
    [-0.019_637_51, -0.078_636, 1.098_273_5],
];
/// Linear sRGB → linear Adobe RGB (same matrix as `darkrune_decode::linear_srgb_to_adobe_rgb`).
pub const SRGB_TO_ADOBE: [[f32; 3]; 3] = [
    [0.715_125_6, 0.284_874_4, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.041_161_9, 0.958_838_1],
];
/// Inverse of [`SRGB_TO_ADOBE`].
pub const ADOBE_TO_SRGB: [[f32; 3]; 3] = [
    [1.398_355_8, -0.398_355_76, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -0.042_928_94, 1.042_928_9],
];

/// Viewer soft-proof settings (transient view state, never part of the recipe).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoftProofSettings {
    /// Proof target (`Off` disables the stage).
    pub profile: ProofProfile,
    /// Highlights pixels that clip / fall outside the proof gamut.
    pub gamut_warning: bool,
    /// CMYK total ink limit in percent (`150..=400`, default `240`).
    pub ink_limit_pct: f32,
}

impl Default for SoftProofSettings {
    fn default() -> Self {
        Self {
            profile: ProofProfile::Off,
            gamut_warning: false,
            ink_limit_pct: DEFAULT_INK_LIMIT_PCT,
        }
    }
}

impl SoftProofSettings {
    /// Returns `true` when the proof stage changes the viewer output.
    pub fn is_active(&self) -> bool {
        self.profile != ProofProfile::Off
    }

    /// Ink limit as a coverage fraction (`1.5..=4.0`), sanitised.
    pub fn ink_limit_fraction(&self) -> f32 {
        let v = if self.ink_limit_pct.is_finite() {
            self.ink_limit_pct
        } else {
            DEFAULT_INK_LIMIT_PCT
        };
        v.clamp(INK_LIMIT_RANGE_PCT.0, INK_LIMIT_RANGE_PCT.1) / 100.0
    }

    /// Packs `[profile_code, gamut_warning (0/1), ink_limit_fraction, 0.0]` for `develop.wgsl`.
    pub fn to_uniform(&self) -> [f32; 4] {
        [
            self.profile.code() as f32,
            if self.gamut_warning && self.is_active() {
                1.0
            } else {
                0.0
            },
            self.ink_limit_fraction(),
            0.0,
        ]
    }
}

/// Result of proofing one pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProofPixel {
    /// Proofed display-linear sRGB colour (before any warning overlay).
    pub rgb: [f32; 3],
    /// `true` when the pixel falls outside the proof gamut.
    pub out_of_gamut: bool,
}

#[inline]
fn mat_mul(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Exact sRGB OETF (matches `linear_to_srgb_channel` in `develop.wgsl`).
#[inline]
pub fn encode_srgb_exact(x: f32) -> f32 {
    let c = if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Exact sRGB EOTF (matches `proof_srgb_decode` in `develop.wgsl`).
#[inline]
pub fn decode_srgb_exact(v: f32) -> f32 {
    let c = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn proof_rgb_space(rgb: [f32; 3], fwd: &[[f32; 3]; 3], inv: &[[f32; 3]; 3]) -> ProofPixel {
    let t = mat_mul(fwd, rgb);
    let out_of_gamut = t
        .iter()
        .any(|&c| c < -RGB_GAMUT_EPS || c > 1.0 + RGB_GAMUT_EPS);
    let clipped = t.map(|c| c.clamp(0.0, 1.0));
    ProofPixel {
        rgb: mat_mul(inv, clipped).map(|c| c.max(0.0)),
        out_of_gamut,
    }
}

/// Naive CMYK print simulation of one display-linear sRGB pixel (see module docs).
pub fn proof_cmyk(rgb: [f32; 3], ink_limit_fraction: f32) -> ProofPixel {
    let s = rgb.map(encode_srgb_exact);
    // Full-GCR separation (identical to `crate::cmyk::srgb_to_cmyk_percent`, as fractions).
    let k = 1.0 - s[0].max(s[1]).max(s[2]);
    let (mut c, mut m, mut y) = if k >= 1.0 - 1e-6 {
        (0.0, 0.0, 0.0)
    } else {
        let inv = 1.0 / (1.0 - k);
        (
            ((1.0 - s[0] - k) * inv).clamp(0.0, 1.0),
            ((1.0 - s[1] - k) * inv).clamp(0.0, 1.0),
            ((1.0 - s[2] - k) * inv).clamp(0.0, 1.0),
        )
    };
    // Colour-managed separation: solve the impure-ink CMY amounts (fixed Jacobi iterations,
    // each ink driving its complementary channel) so the paper-relative print matches the
    // target wherever the inks can reach it; unreachable colours clamp and leave a residual.
    let kt = 1.0 - BLACK_DENSITY * k;
    let mut ink = [c, m, y];
    for _ in 0..SEPARATION_ITERATIONS {
        let prev = ink;
        for ch in 0..3 {
            let target_t = ((BLACK_DENSITY * s[ch] + 1.0 - BLACK_DENSITY) / kt).clamp(0.0, 1.0);
            let mut others = 1.0;
            for (i, amount) in prev.iter().enumerate() {
                if i != ch {
                    others *= 1.0 - INK_ABSORPTION[i][ch] * amount;
                }
            }
            let own_t = target_t / others.max(1e-4);
            ink[ch] = ((1.0 - own_t) / INK_ABSORPTION[ch][ch]).clamp(0.0, 1.0);
        }
    }
    [c, m, y] = ink;
    // Total area coverage limit: scale CMY so C + M + Y + K <= limit (K is preserved).
    let limit =
        ink_limit_fraction.clamp(INK_LIMIT_RANGE_PCT.0 / 100.0, INK_LIMIT_RANGE_PCT.1 / 100.0);
    let cmy = c + m + y;
    let total = cmy + k;
    let mut tac_limited = false;
    if total > limit && cmy > 1e-6 {
        let scale = ((limit - k).max(0.0) / cmy).clamp(0.0, 1.0);
        c *= scale;
        m *= scale;
        y *= scale;
        tac_limited = total - limit > 0.005;
    }
    // Re-synthesis with impure inks, finite black density and paper white (encoded sRGB).
    let mut printed = [0.0_f32; 3];
    let mut deviation = 0.0_f32;
    for ch in 0..3 {
        let p = PAPER_WHITE[ch]
            * kt
            * (1.0 - INK_ABSORPTION[0][ch] * c)
            * (1.0 - INK_ABSORPTION[1][ch] * m)
            * (1.0 - INK_ABSORPTION[2][ch] * y);
        printed[ch] = p;
        // Paper-relative colour: 0 = solid K black, 1 = paper white.
        let black = PAPER_WHITE[ch] * (1.0 - BLACK_DENSITY);
        let rel = (p - black) / (PAPER_WHITE[ch] - black);
        deviation = deviation.max((rel - s[ch]).abs());
    }
    ProofPixel {
        rgb: printed.map(decode_srgb_exact),
        out_of_gamut: tac_limited || deviation > CMYK_GAMUT_TOLERANCE,
    }
}

/// Proofs one display-linear sRGB pixel (no warning overlay).
pub fn proof_pixel(rgb: [f32; 3], settings: &SoftProofSettings) -> ProofPixel {
    let rgb = rgb.map(|c| if c.is_finite() { c } else { 0.0 });
    match settings.profile {
        ProofProfile::Off => ProofPixel {
            rgb,
            out_of_gamut: false,
        },
        ProofProfile::Srgb => {
            let out_of_gamut = rgb
                .iter()
                .any(|&c| c < -RGB_GAMUT_EPS || c > 1.0 + RGB_GAMUT_EPS);
            ProofPixel {
                rgb: rgb.map(|c| c.clamp(0.0, 1.0)),
                out_of_gamut,
            }
        }
        ProofProfile::DisplayP3 => proof_rgb_space(rgb, &SRGB_TO_P3, &P3_TO_SRGB),
        ProofProfile::AdobeRgb => proof_rgb_space(rgb, &SRGB_TO_ADOBE, &ADOBE_TO_SRGB),
        ProofProfile::Cmyk => proof_cmyk(rgb, settings.ink_limit_fraction()),
    }
}

/// Full viewer proof stage: proofs the pixel and composites the gamut-warning overlay when
/// enabled. This is the CPU twin of `apply_soft_proof` in `shaders/develop.wgsl`.
pub fn apply_soft_proof(rgb: [f32; 3], settings: &SoftProofSettings) -> ([f32; 3], bool) {
    if !settings.is_active() {
        return (rgb, false);
    }
    let p = proof_pixel(rgb, settings);
    if settings.gamut_warning && p.out_of_gamut {
        let mut o = p.rgb;
        for ch in 0..3 {
            o[ch] += (GAMUT_WARNING_COLOR[ch] - o[ch]) * GAMUT_WARNING_MIX;
        }
        (o, true)
    } else {
        (p.rgb, p.out_of_gamut)
    }
}

/// Proofs an encoded-sRGB (`[0, 1]`) buffer in place (used by the CPU preview path), returning
/// the fraction of pixels flagged out of gamut.
pub fn apply_soft_proof_srgb_buffer(px: &mut [[f32; 3]], settings: &SoftProofSettings) -> f32 {
    if !settings.is_active() || px.is_empty() {
        return 0.0;
    }
    let mut flagged = 0usize;
    for p in px.iter_mut() {
        let lin = p.map(decode_srgb_exact);
        let (out, oog) = apply_soft_proof(lin, settings);
        if oog {
            flagged += 1;
        }
        *p = out.map(encode_srgb_exact);
    }
    flagged as f32 / px.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(profile: ProofProfile) -> SoftProofSettings {
        SoftProofSettings {
            profile,
            gamut_warning: false,
            ink_limit_pct: DEFAULT_INK_LIMIT_PCT,
        }
    }

    #[allow(clippy::needless_range_loop)]
    fn mat_close_identity(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) {
        for i in 0..3 {
            for j in 0..3 {
                let v: f32 = (0..3).map(|k| a[i][k] * b[k][j]).sum();
                let want = if i == j { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-5, "({i},{j}) = {v}");
            }
        }
    }

    #[test]
    fn inverse_matrices_are_inverses_and_rows_preserve_neutrals() {
        mat_close_identity(&SRGB_TO_P3, &P3_TO_SRGB);
        mat_close_identity(&SRGB_TO_ADOBE, &ADOBE_TO_SRGB);
        for m in [SRGB_TO_P3, SRGB_TO_ADOBE, P3_TO_SRGB, ADOBE_TO_SRGB] {
            for row in m {
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn slugs_round_trip_and_aliases() {
        for p in ProofProfile::ALL {
            assert_eq!(ProofProfile::from_slug(p.slug()), Some(p));
        }
        assert_eq!(ProofProfile::from_slug("P3"), Some(ProofProfile::DisplayP3));
        assert_eq!(
            ProofProfile::from_slug("adobe_rgb"),
            Some(ProofProfile::AdobeRgb)
        );
        assert_eq!(ProofProfile::from_slug("lab"), None);
        let json = serde_json::to_string(&ProofProfile::AdobeRgb).unwrap();
        assert_eq!(json, "\"adobe-rgb\"");
    }

    #[test]
    fn off_is_identity_and_rgb_proofs_preserve_in_gamut_colours() {
        let c = [0.31, 0.12, 0.66];
        assert_eq!(apply_soft_proof(c, &s(ProofProfile::Off)), (c, false));
        for p in [
            ProofProfile::Srgb,
            ProofProfile::DisplayP3,
            ProofProfile::AdobeRgb,
        ] {
            let out = proof_pixel(c, &s(p));
            assert!(!out.out_of_gamut, "{p:?}");
            for (&got, &want) in out.rgb.iter().zip(c.iter()) {
                assert!((got - want).abs() < 1e-5, "{p:?} {out:?}");
            }
        }
    }

    #[test]
    fn rgb_proofs_flag_and_clip_out_of_gamut_values() {
        // A super-saturated (negative blue) colour is out of every RGB gamut here.
        let wide = [0.9, 0.2, -0.05];
        for p in [
            ProofProfile::Srgb,
            ProofProfile::DisplayP3,
            ProofProfile::AdobeRgb,
        ] {
            let out = proof_pixel(wide, &s(p));
            assert!(out.out_of_gamut, "{p:?}");
            assert!(out.rgb.iter().all(|&c| c >= 0.0));
        }
        // Over-range highlights clip in sRGB.
        assert!(proof_pixel([1.2, 0.5, 0.5], &s(ProofProfile::Srgb)).out_of_gamut);
    }

    #[test]
    fn cmyk_neutrals_stay_neutral_relative_and_never_warn() {
        for v in [0.0_f32, 0.02, 0.18, 0.5, 0.9, 1.0] {
            let out = proof_cmyk([v, v, v], 2.4);
            assert!(!out.out_of_gamut, "grey {v}: {out:?}");
            // Paper white caps highlights; solid black is lifted (reduced paper contrast).
            assert!(out.rgb[0] <= decode_srgb_exact(PAPER_WHITE[0]) + 1e-6);
            assert!(out.rgb[0] >= decode_srgb_exact(PAPER_WHITE[0] * (1.0 - BLACK_DENSITY)) - 1e-6);
        }
        let white = proof_cmyk([1.0; 3], 2.4);
        assert!((white.rgb[0] - decode_srgb_exact(PAPER_WHITE[0])).abs() < 1e-6);
        let black = proof_cmyk([0.0; 3], 2.4);
        assert!(black.rgb[1] > 0.0005, "print black is not a perfect black");
    }

    #[test]
    fn cmyk_saturated_primaries_lose_gamut_and_warn() {
        // Fully saturated sRGB blue/green/cyan cannot be reproduced by impure inks.
        for c in [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 1.0, 1.0]] {
            let out = proof_cmyk(c, 2.4);
            assert!(out.out_of_gamut, "{c:?} -> {out:?}");
        }
        // Skin tones, browns and muted greens are printable (the separation solve absorbs the
        // impure-ink hue error).
        for c in [
            [0.5647, 0.3515, 0.2346],
            [0.80, 0.45, 0.28],
            [0.12, 0.06, 0.03],
            [0.20, 0.30, 0.12],
        ] {
            let out = proof_cmyk(c, 2.4);
            assert!(!out.out_of_gamut, "{c:?} -> {out:?}");
            // In-gamut colours reproduce paper-relatively (relative colorimetric intent).
            let s = c.map(encode_srgb_exact);
            for ch in 0..3 {
                let p = encode_srgb_exact(out.rgb[ch]);
                let black = PAPER_WHITE[ch] * (1.0 - BLACK_DENSITY);
                let rel = (p - black) / (PAPER_WHITE[ch] - black);
                assert!((rel - s[ch]).abs() < CMYK_GAMUT_TOLERANCE, "{c:?} ch{ch}");
            }
        }
    }

    #[test]
    fn ink_limit_engages_on_dark_saturated_colours() {
        // Deep blue needs heavy C + M on top of K≈0.5: limited at 160% but not at 300%.
        let deep_blue = [0.0, 0.0, decode_srgb_exact(0.5)];
        let limited = proof_cmyk(deep_blue, 1.6);
        let free = proof_cmyk(deep_blue, 3.0);
        assert!(limited.out_of_gamut);
        assert!(limited.rgb[2] > free.rgb[2] - 1e-6, "less ink → lighter");
        assert_ne!(limited.rgb, free.rgb);
    }

    #[test]
    fn gamut_warning_overlay_and_buffer_stats() {
        let mut cfg = s(ProofProfile::Cmyk);
        cfg.gamut_warning = true;
        let (o, oog) = apply_soft_proof([0.0, 0.0, 1.0], &cfg);
        assert!(oog);
        assert!(o[0] > 0.5 && o[1] < 0.2, "magenta overlay {o:?}");
        let mut buf = vec![[0.5, 0.5, 0.5], [0.0, 0.0, 1.0]];
        let frac = apply_soft_proof_srgb_buffer(&mut buf, &cfg);
        assert!((frac - 0.5).abs() < 1e-6);
        // Uniform packing + sanitising.
        cfg.ink_limit_pct = f32::NAN;
        assert_eq!(cfg.to_uniform(), [4.0, 1.0, 2.4, 0.0]);
        cfg.ink_limit_pct = 999.0;
        assert_eq!(cfg.to_uniform()[2], 4.0);
        assert_eq!(
            SoftProofSettings::default().to_uniform(),
            [0.0, 0.0, 2.4, 0.0]
        );
        // Old settings JSON without the struct still deserialises (serde default).
        let d: SoftProofSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(d, SoftProofSettings::default());
    }
}
