//! Resolution-independent grain noise and the six-emulsion develop film grain.
//!
//! Everything here is anchored to the frame (units of its short edge), never to pixels, and is
//! mirrored 1:1 by `shaders/develop.wgsl` and `shaders/creative_compose.wgsl`.
//!
//! The noise blends one random plane (value and slope) per vertex of a rotated triangular lattice
//! and normalises the result to unit variance at every point, so neither the lattice nor its
//! spacing show. Averaging it over a pixel follows Selwyn's law (RMS inversely proportional to
//! the pixel size once a pixel is larger than a grain), which [`GrainOctaves`] applies
//! analytically instead of letting it alias.

use crate::GrainType;
use crate::creative_math::pcg_hash_u32;

/// Short edge of the reference scan, in pixels, in which film grain cell sizes are expressed
/// (about a 24 MP frame).
pub const GRAIN_REF_SHORT_EDGE: f32 = 4000.0;

/// Pixels wider than this many cells switch to the next coarser noise level.
const LEVEL_FOOTPRINT: f32 = 1.25;
/// Width of the box filter, in cells, that lowers the noise variance to one half.
const HALF_VARIANCE_CELLS: f32 = 1.08;
/// Strength of the random slopes. Tuned so that the noise is equally busy at vertices and
/// between them; without slopes every vertex shows as a flat dot.
const SLOPE: f32 = 1.5;

/// Hash of a lattice cell: a single PCG round over a Weyl combination of the coordinates.
#[inline]
pub(crate) fn hash_cell(i: u32, j: u32, seed: u32) -> u32 {
    pcg_hash_u32(
        i.wrapping_mul(0x9E37_79B1)
            .wrapping_add(j.wrapping_mul(0x85EB_CA77))
            .wrapping_add(seed),
    )
}

/// Vertices of the lattice triangle around a point: hash, unit-variance weight, and offset of the
/// point from the vertex.
#[inline]
fn triangle_lattice(x: f32, y: f32, seed: u32) -> [(u32, f32, [f32; 2]); 3] {
    // Unit edges at 0.3 rad and 0.3 rad + 60 degrees, and the inverse of that basis.
    const E0: [f32; 2] = [0.955_336_5, 0.295_520_2];
    const E1: [f32; 2] = [0.221_740_24, 0.975_105_8];
    let s = 1.125_955_2 * x - 0.256_043_57 * y;
    let t = -0.341_237_34 * x + 1.103_127_6 * y;
    let (i, j) = (s.floor(), t.floor());
    let (fs, ft) = (s - i, t - j);
    let (i, j) = (i as i32 as u32, j as i32 as u32);

    let upper = fs + ft >= 1.0;
    let (h2, far) = if upper {
        (hash_cell(i.wrapping_add(1), j.wrapping_add(1), seed), 1.0)
    } else {
        (hash_cell(i, j, seed), 0.0)
    };
    // Barycentric weights.
    let w = if upper {
        [1.0 - ft, 1.0 - fs, fs + ft - 1.0]
    } else {
        [fs, ft, 1.0 - fs - ft]
    };
    let d = [fs * E0[0] + ft * E1[0], fs * E0[1] + ft * E1[1]];
    let d0 = [d[0] - E0[0], d[1] - E0[1]];
    let d1 = [d[0] - E1[0], d[1] - E1[1]];
    let d2 = [d[0] - far * (E0[0] + E1[0]), d[1] - far * (E0[1] + E1[1])];
    let var = |w: f32, d: [f32; 2]| w * w * (1.0 + SLOPE * SLOPE * (d[0] * d[0] + d[1] * d[1]));
    let norm = 1.0 / (var(w[0], d0) + var(w[1], d1) + var(w[2], d2)).sqrt();
    [
        (hash_cell(i.wrapping_add(1), j, seed), w[0] * norm, d0),
        (hash_cell(i, j.wrapping_add(1), seed), w[1] * norm, d1),
        (h2, w[2] * norm, d2),
    ]
}

/// Three independent zero-mean, unit-variance uniforms from one hash.
#[inline]
fn hash_uniforms(h: u32) -> [f32; 3] {
    const SQRT_3: f32 = 1.732_050_8;
    [0, 10, 20].map(|shift| ((h >> shift) & 1023) as f32 * (2.0 * SQRT_3 / 1023.0) - SQRT_3)
}

/// Smooth zero-mean, unit-variance noise with a unit cell and no visible lattice.
#[inline]
pub fn grain_noise(x: f32, y: f32, seed: u32) -> f32 {
    let mut n = 0.0;
    for (h, w, d) in triangle_lattice(x, y, seed) {
        let u = hash_uniforms(h);
        n += w * (u[0] + SLOPE * (u[1] * d[0] + u[2] * d[1]));
    }
    n
}

/// [`grain_noise`] scaled by `luma` in all channels plus independent noise scaled by `chroma`.
#[inline]
pub fn grain_noise_rgb(x: f32, y: f32, seed: u32, luma: f32, chroma: f32) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (h, w, d) in triangle_lattice(x, y, seed) {
        let u = hash_uniforms(h);
        let v = luma * (u[0] + SLOPE * (u[1] * d[0] + u[2] * d[1]));
        let c = hash_uniforms(pcg_hash_u32(h));
        for (ch, o) in out.iter_mut().enumerate() {
            let slope = c[(ch + 1) % 3] * d[0] + c[(ch + 2) % 3] * d[1];
            *o += w * (v + chroma * (c[ch] + SLOPE * slope));
        }
    }
    out
}

/// The two noise octaves that represent a grain at a given pixel size.
///
/// The fine octave has cells of `cell`, the coarse one of twice that. When a pixel grows past the
/// fine cells the pair moves up one octave at a time with a cross-fade, and `gain` drops by the
/// exact RMS that averaging over the pixel removes.
#[derive(Clone, Copy, Debug)]
pub struct GrainOctaves {
    /// Coordinate multiplier of the finer octave; the coarser one uses half of it.
    pub frequency: f32,
    pub seed: u32,
    pub fine_weight: f32,
    pub coarse_weight: f32,
    pub gain: f32,
    /// `1` while grains are resolved, `0` once a pixel averages over several of them.
    pub resolved: f32,
}

impl GrainOctaves {
    /// `cell` and `footprint` (the pixel size) share one unit; `coarse_variance` is the share of
    /// the variance carried by the coarse octave.
    #[inline]
    pub fn new(cell: f32, coarse_variance: f32, footprint: f32, seed: u32) -> Self {
        let lod = (LEVEL_FOOTPRINT * footprint / cell)
            .max(1.0)
            .log2()
            .min(16.0);
        let level = lod.floor();
        let fade = lod - level;
        let start = if level < 0.5 { coarse_variance } else { 0.0 };
        let coarse = start + (1.0 - start) * fade;
        let ratio = footprint / (HALF_VARIANCE_CELLS * cell);
        let r2 = ratio * ratio;
        let variance = (1.0 - coarse_variance) / (1.0 + r2) + coarse_variance / (1.0 + 0.25 * r2);
        Self {
            frequency: 1.0 / (cell * (1u32 << level as u32) as f32),
            seed: seed.wrapping_add((level as u32).wrapping_mul(0x9E37_79B9)),
            fine_weight: (1.0 - coarse).sqrt(),
            coarse_weight: coarse.sqrt(),
            gain: variance.sqrt(),
            resolved: 1.0 - lod.min(1.0),
        }
    }

    #[inline]
    fn coarse_seed(&self) -> u32 {
        self.seed.wrapping_add(0x9E37_79B9)
    }

    /// Unit-variance noise at `p`; multiply by [`Self::gain`].
    #[inline]
    pub fn sample(&self, p: [f32; 2]) -> f32 {
        let q = [p[0] * self.frequency, p[1] * self.frequency];
        let mut n = 0.0;
        if self.fine_weight > 1e-3 {
            n += self.fine_weight * grain_noise(q[0], q[1], self.seed);
        }
        if self.coarse_weight > 1e-3 {
            n += self.coarse_weight * grain_noise(q[0] * 0.5, q[1] * 0.5, self.coarse_seed());
        }
        n
    }

    /// RGB variant of [`Self::sample`] with separate luma and per-channel chroma strengths.
    #[inline]
    pub fn sample_rgb(&self, p: [f32; 2], luma: f32, chroma: f32) -> [f32; 3] {
        let q = [p[0] * self.frequency, p[1] * self.frequency];
        let mut out = [0.0; 3];
        if self.fine_weight > 1e-3 {
            let w = self.fine_weight;
            out = grain_noise_rgb(q[0], q[1], self.seed, luma * w, chroma * w);
        }
        if self.coarse_weight > 1e-3 {
            let w = self.coarse_weight;
            let n = grain_noise_rgb(
                q[0] * 0.5,
                q[1] * 0.5,
                self.coarse_seed(),
                luma * w,
                chroma * w,
            );
            for (o, v) in out.iter_mut().zip(n) {
                *o += v;
            }
        }
        out
    }
}

/// Character of one emulsion.
struct Emulsion {
    /// Grain cell size relative to `Fine`.
    size: f32,
    /// Share of the variance in clumps twice the grain size.
    clumping: f32,
    /// Flattens peaks into distinct specks with firm edges.
    hardness: f32,
    /// Favours few dark specks over bright ones.
    skew: f32,
    /// Restores unit variance after `hardness` and `skew`.
    norm: f32,
    /// RMS at middle grey for `amount = 1`, relative to the signal.
    strength: f32,
    /// How much of the grain survives in deep shadows and highlights.
    reach: f32,
}

const fn emulsion(grain_type: GrainType) -> Emulsion {
    let (size, clumping, hardness, skew, norm, strength, reach) = match grain_type {
        GrainType::Fine => (1.0, 0.20, 0.0, 0.0, 1.0, 0.178, 0.0),
        GrainType::SilverRich => (1.15, 0.40, 0.3, 0.10, 1.269, 0.211, 0.2),
        GrainType::Soft => (1.6, 0.55, 0.0, 0.0, 1.0, 0.111, 0.0),
        GrainType::Cubic => (1.4, 0.50, 1.0, 0.08, 1.66, 0.228, 0.1),
        GrainType::Tabular => (0.8, 0.0, 0.5, 0.0, 1.41, 0.144, 0.0),
        GrainType::Harsh => (1.6, 0.35, 0.8, 0.12, 1.54, 0.400, 0.5),
    };
    Emulsion {
        size,
        clumping,
        hardness,
        skew,
        norm,
        strength,
        reach,
    }
}

/// Film grain of one recipe at one output resolution.
#[derive(Clone, Copy, Debug)]
pub struct FilmGrain {
    octaves: GrainOctaves,
    grain_type: GrainType,
    strength: f32,
}

impl FilmGrain {
    /// `short_edge_px` is how many output pixels the photo's full (uncropped) short edge covers.
    /// Returns `None` when `amount` is off, which leaves the image untouched.
    pub fn new(grain_type: GrainType, amount: f32, size: f32, short_edge_px: f32) -> Option<Self> {
        if amount.is_nan() || amount <= 0.001 {
            return None;
        }
        let size = if size.is_finite() {
            size.clamp(0.0, 1.0)
        } else {
            0.35
        };
        let e = emulsion(grain_type);
        let cell = (1.2 + 2.6 * size) * e.size;
        let footprint = GRAIN_REF_SHORT_EDGE / short_edge_px.max(1.0);
        let octaves = GrainOctaves::new(cell, e.clumping, footprint, 0x51F1_5EED);
        Some(Self {
            octaves,
            grain_type,
            strength: amount * e.strength * octaves.gain,
        })
    }

    /// Applies the grain to a scene-linear pixel at `p`, in units of the photo's short edge.
    #[inline]
    pub fn apply(&self, rgb: [f32; 3], p: [f32; 2]) -> [f32; 3] {
        let e = emulsion(self.grain_type);
        let q = [p[0] * GRAIN_REF_SHORT_EDGE, p[1] * GRAIN_REF_SHORT_EDGE];
        let n = self.octaves.sample(q);
        // Firm, skewed specks while grains are resolved; averages of many grains are Gaussian.
        let speck = e.norm * (n / (1.0 + e.hardness * n * n).sqrt() - e.skew * (n * n - 1.0));
        let n = n + (speck - n) * self.octaves.resolved;

        // Density noise, so hue is kept and pure black stays black. As seen on screen it is
        // strongest in the mid-tones and dies out towards black and in blown highlights.
        let luma = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).max(0.0);
        let t = luma / (luma + 0.18);
        let mid = (4.0 * t * (1.0 - t)).sqrt();
        let tone = 4.0 * (1.0 - t) * (1.0 - t) * (mid + (1.0 - mid) * e.reach);
        let gain = (n * self.strength * tone).exp();
        [rgb[0] * gain, rgb[1] * gain, rgb[2] * gain]
    }
}
