//! Output color spaces and embedded ICC output profiles (Capture One "Process Recipe" parity).
//!
//! Pure-Rust, dependency-free writer for minimal **ICC v2.1 display-class matrix/TRC profiles**
//! (`mntr`, `RGB `, PCS `XYZ `, D50) covering every [`ExportColorSpace`]:
//!
//! | Color space        | Primaries (x, y)                           | White | TRC                  |
//! |--------------------|--------------------------------------------|-------|----------------------|
//! | sRGB IEC61966-2.1  | R .64/.33, G .30/.60, B .15/.06            | D65   | sRGB piecewise (1024 `curv`) |
//! | Display P3         | R .680/.320, G .265/.690, B .150/.060      | D65   | sRGB piecewise (1024 `curv`) |
//! | Adobe RGB (1998)   | R .64/.33, G .21/.71, B .15/.06            | D65   | pure gamma `563/256` |
//!
//! Colorants are Bradford-adapted from D65 to the D50 PCS and quantized to `s15Fixed16` so that
//! `rXYZ + gXYZ + bXYZ == wtpt (D50)` exactly. Profiles are generated once and cached.
//!
//! [`embed_icc_profile`] injects the profile into encoded JPEG (`APP2 ICC_PROFILE`, chunked
//! `≤ 65519` bytes), PNG (`iCCP`, zlib), TIFF (tag `34675`), and WebP (`VP8X` + `ICCP`) bytes via
//! the shared [`crate::container`] helpers.
//!
//! **`strip_metadata` semantics:** the ICC profile describes how to interpret pixel values (it is
//! color data, not camera/personal metadata), so it is embedded even when `strip_metadata` is set.
//! Without it, Display P3 / Adobe RGB exports would be misread as sRGB by every viewer.

use std::sync::OnceLock;

use crate::container::{self, ContainerError, TIFF_TYPE_UNDEFINED, WEBP_FLAG_ICC, WebpPlacement};
use crate::export::{ExportColorSpace, ExportFormat};

/// Adobe RGB (1998) transfer exponent `563/256 = 2.19921875` (exact in `u8Fixed8`).
pub const ADOBE_RGB_GAMMA: f32 = 563.0 / 256.0;

/// CIE xy chromaticity of D65.
pub const D65_XY: [f64; 2] = [0.3127, 0.3290];
/// ICC PCS illuminant D50 (`XYZ`), as encoded by ICC.1 (`0xF6D6`, `0x10000`, `0xD32D`).
pub const D50_XYZ: [f64; 3] = [0.9642, 1.0, 0.8249];

pub const SRGB_PRIMARIES: [[f64; 2]; 3] = [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]];
pub const DISPLAY_P3_PRIMARIES: [[f64; 2]; 3] = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];
pub const ADOBE_RGB_PRIMARIES: [[f64; 2]; 3] = [[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]];

/// Converts linear Rec.709 / sRGB (D65) into linear Adobe RGB (1998) (D65), derived from the
/// CIE 1931 primaries (`M_adobe⁻¹ · M_srgb`; rows sum to `1.0` so neutrals stay neutral).
#[inline]
pub fn linear_srgb_to_adobe_rgb(rgb: [f32; 3]) -> [f32; 3] {
    let r = rgb[0].max(0.0);
    let g = rgb[1].max(0.0);
    let b = rgb[2].max(0.0);
    [
        (0.715_125_6_f32 * r + 0.284_874_4_f32 * g).max(0.0),
        g,
        (0.041_161_9_f32 * g + 0.958_838_1_f32 * b).max(0.0),
    ]
}

/// Encodes linear Adobe RGB into its `563/256` gamma transfer (`[0, 1]`).
#[inline]
pub fn adobe_rgb_encode(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        x.powf(1.0 / ADOBE_RGB_GAMMA)
    }
}

/// Decodes an Adobe RGB `563/256` gamma value back to linear.
#[inline]
pub fn adobe_rgb_decode(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else {
        v.min(1.0).powf(ADOBE_RGB_GAMMA)
    }
}

/// Exact sRGB IEC 61966-2-1 EOTF (encoded → linear).
#[inline]
pub fn srgb_decode(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else if v <= 0.04045 {
        v / 12.92
    } else {
        ((v.min(1.0) + 0.055) / 1.055).powf(2.4)
    }
}

/// Decodes an encoded output value of `cs` to linear light.
#[inline]
pub fn decode_output_trc(cs: ExportColorSpace, v: f32) -> f32 {
    match cs {
        ExportColorSpace::AdobeRgb => adobe_rgb_decode(v),
        ExportColorSpace::Srgb | ExportColorSpace::DisplayP3 => srgb_decode(v),
    }
}

/// Encodes linear light into the output transfer function of `cs`.
#[inline]
pub fn encode_output_trc(cs: ExportColorSpace, x: f32) -> f32 {
    match cs {
        ExportColorSpace::AdobeRgb => adobe_rgb_encode(x),
        ExportColorSpace::Srgb | ExportColorSpace::DisplayP3 => rune_editor_core::linear_to_srgb(x),
    }
}

/// Builds the `RGB → XYZ` matrix (columns = colorant XYZ, `Y_white = 1`) from xy primaries.
pub fn rgb_to_xyz_matrix(primaries: [[f64; 2]; 3], white_xy: [f64; 2]) -> [[f64; 3]; 3] {
    let xyz = |xy: [f64; 2]| [xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1]];
    let p = [xyz(primaries[0]), xyz(primaries[1]), xyz(primaries[2])];
    // Columns are primaries.
    let m = [
        [p[0][0], p[1][0], p[2][0]],
        [p[0][1], p[1][1], p[2][1]],
        [p[0][2], p[1][2], p[2][2]],
    ];
    let w = xyz(white_xy);
    let s = mat3_mul_vec(mat3_inv(m), w);
    [
        [m[0][0] * s[0], m[0][1] * s[1], m[0][2] * s[2]],
        [m[1][0] * s[0], m[1][1] * s[1], m[1][2] * s[2]],
        [m[2][0] * s[0], m[2][1] * s[1], m[2][2] * s[2]],
    ]
}

fn mat3_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn mat3_mul_vec(a: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}

/// Inverse of a 3×3 matrix (callers only pass well-conditioned colorimetric matrices).
pub fn mat3_inv(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let inv_det = 1.0 / det;
    [
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv_det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_det,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv_det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_det,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv_det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_det,
        ],
    ]
}

/// Bradford chromatic adaptation matrix from `src_white` to `dst_white` (both `XYZ`, `Y = 1`).
pub fn bradford_adaptation(src_white: [f64; 3], dst_white: [f64; 3]) -> [[f64; 3]; 3] {
    const B: [[f64; 3]; 3] = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let s = mat3_mul_vec(B, src_white);
    let d = mat3_mul_vec(B, dst_white);
    let diag = [
        [d[0] / s[0], 0.0, 0.0],
        [0.0, d[1] / s[1], 0.0],
        [0.0, 0.0, d[2] / s[2]],
    ];
    mat3_mul(mat3_inv(B), mat3_mul(diag, B))
}

/// Tone reproduction curve stored in the profile's `rTRC`/`gTRC`/`bTRC` tags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IccTrc {
    /// sRGB piecewise curve sampled as a 1024-entry `curv` table.
    SrgbPiecewise,
    /// Pure power-law gamma stored as a single `u8Fixed8` `curv` entry.
    Gamma(f64),
}

/// Description of an RGB matrix/TRC output profile.
#[derive(Clone, Debug)]
pub struct RgbProfileSpec {
    pub description: &'static str,
    pub primaries: [[f64; 2]; 3],
    pub white_xy: [f64; 2],
    pub trc: IccTrc,
}

impl RgbProfileSpec {
    pub fn for_color_space(cs: ExportColorSpace) -> Self {
        match cs {
            ExportColorSpace::Srgb => Self {
                description: "sRGB IEC61966-2.1",
                primaries: SRGB_PRIMARIES,
                white_xy: D65_XY,
                trc: IccTrc::SrgbPiecewise,
            },
            ExportColorSpace::DisplayP3 => Self {
                description: "Display P3",
                primaries: DISPLAY_P3_PRIMARIES,
                white_xy: D65_XY,
                trc: IccTrc::SrgbPiecewise,
            },
            ExportColorSpace::AdobeRgb => Self {
                description: "Adobe RGB (1998) compatible",
                primaries: ADOBE_RGB_PRIMARIES,
                white_xy: D65_XY,
                trc: IccTrc::Gamma(563.0 / 256.0),
            },
        }
    }

    /// D50-adapted colorant columns `[rXYZ, gXYZ, bXYZ]` as quantized `s15Fixed16` integers,
    /// nudged so each row sums exactly to the encoded D50 PCS white.
    pub fn d50_colorants_fixed(&self) -> [[i32; 3]; 3] {
        let m = rgb_to_xyz_matrix(self.primaries, self.white_xy);
        let w = [
            self.white_xy[0] / self.white_xy[1],
            1.0,
            (1.0 - self.white_xy[0] - self.white_xy[1]) / self.white_xy[1],
        ];
        let adapted = mat3_mul(bradford_adaptation(w, D50_XYZ), m);
        let d50_fixed = [s15f16(D50_XYZ[0]), s15f16(D50_XYZ[1]), s15f16(D50_XYZ[2])];
        let mut cols = [[0i32; 3]; 3];
        for (row, &target) in d50_fixed.iter().enumerate() {
            let mut sum = 0i32;
            for (col, cell) in cols.iter_mut().enumerate() {
                cell[row] = s15f16(adapted[row][col]);
                sum += cell[row];
            }
            // Absorb rounding residue into the green colorant (largest Y contributor).
            cols[1][row] += target - sum;
        }
        cols
    }
}

#[inline]
fn s15f16(v: f64) -> i32 {
    (v * 65_536.0).round() as i32
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn pad4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn xyz_tag(xyz: [i32; 3]) -> Vec<u8> {
    let mut t = Vec::with_capacity(20);
    t.extend_from_slice(b"XYZ \0\0\0\0");
    for v in xyz {
        t.extend_from_slice(&v.to_be_bytes());
    }
    t
}

fn curv_tag(trc: IccTrc) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend_from_slice(b"curv\0\0\0\0");
    match trc {
        IccTrc::Gamma(g) => {
            push_u32(&mut t, 1);
            let fixed = (g * 256.0).round().clamp(0.0, 65_535.0) as u16;
            t.extend_from_slice(&fixed.to_be_bytes());
        }
        IccTrc::SrgbPiecewise => {
            const N: usize = 1024;
            push_u32(&mut t, N as u32);
            for i in 0..N {
                let v = i as f64 / (N - 1) as f64;
                let lin = if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                };
                let q = (lin * 65_535.0).round().clamp(0.0, 65_535.0) as u16;
                t.extend_from_slice(&q.to_be_bytes());
            }
        }
    }
    t
}

/// ICC v2 `textDescriptionType` (`desc`) with ASCII invariant description only.
fn desc_tag(text: &str) -> Vec<u8> {
    let ascii: Vec<u8> = text.bytes().filter(u8::is_ascii).collect();
    let mut t = Vec::new();
    t.extend_from_slice(b"desc\0\0\0\0");
    push_u32(&mut t, ascii.len() as u32 + 1);
    t.extend_from_slice(&ascii);
    t.push(0);
    push_u32(&mut t, 0); // Unicode language code
    push_u32(&mut t, 0); // Unicode count
    t.extend_from_slice(&[0, 0]); // ScriptCode code
    t.push(0); // ScriptCode count
    t.extend_from_slice(&[0u8; 67]);
    t
}

fn text_tag(text: &str) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend_from_slice(b"text\0\0\0\0");
    t.extend(text.bytes().filter(u8::is_ascii));
    t.push(0);
    t
}

/// Serializes a complete ICC v2.1 display (`mntr`) RGB matrix/TRC profile.
pub fn build_rgb_matrix_trc_profile(spec: &RgbProfileSpec) -> Vec<u8> {
    let cols = spec.d50_colorants_fixed();
    let d50 = [s15f16(D50_XYZ[0]), s15f16(D50_XYZ[1]), s15f16(D50_XYZ[2])];

    // (signature, data). TRC data is written once and shared by r/g/bTRC.
    let blobs: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"desc", desc_tag(spec.description)),
        (
            *b"cprt",
            text_tag("No copyright, use freely (CC0). Generated by Rune Darkroom."),
        ),
        (*b"wtpt", xyz_tag(d50)),
        (*b"rXYZ", xyz_tag(cols[0])),
        (*b"gXYZ", xyz_tag(cols[1])),
        (*b"bXYZ", xyz_tag(cols[2])),
        (*b"rTRC", curv_tag(spec.trc)),
    ];
    let shared_trc = [*b"gTRC", *b"bTRC"];
    let tag_count = blobs.len() + shared_trc.len();

    let header_len = 128usize;
    let table_len = 4 + 12 * tag_count;
    let mut data = Vec::new();
    let mut table: Vec<([u8; 4], u32, u32)> = Vec::with_capacity(tag_count);
    let mut trc_entry = (0u32, 0u32);
    for (sig, blob) in &blobs {
        let off = (header_len + table_len + data.len()) as u32;
        table.push((*sig, off, blob.len() as u32));
        if sig == b"rTRC" {
            trc_entry = (off, blob.len() as u32);
        }
        data.extend_from_slice(blob);
        pad4(&mut data);
    }
    for sig in shared_trc {
        table.push((sig, trc_entry.0, trc_entry.1));
    }

    let total = header_len + table_len + data.len();
    let mut out = Vec::with_capacity(total);
    push_u32(&mut out, total as u32); // 0: profile size
    out.extend_from_slice(&[0u8; 4]); // 4: preferred CMM
    push_u32(&mut out, 0x0210_0000); // 8: version 2.1.0
    out.extend_from_slice(b"mntr"); // 12: device class
    out.extend_from_slice(b"RGB "); // 16: color space
    out.extend_from_slice(b"XYZ "); // 20: PCS
    for v in [2026u16, 1, 1, 0, 0, 0] {
        out.extend_from_slice(&v.to_be_bytes()); // 24: date/time (deterministic)
    }
    out.extend_from_slice(b"acsp"); // 36: file signature
    out.extend_from_slice(&[0u8; 4]); // 40: primary platform
    out.extend_from_slice(&[0u8; 4]); // 44: flags
    out.extend_from_slice(&[0u8; 4]); // 48: device manufacturer
    out.extend_from_slice(&[0u8; 4]); // 52: device model
    out.extend_from_slice(&[0u8; 8]); // 56: device attributes
    push_u32(&mut out, 0); // 64: rendering intent (perceptual)
    for v in d50 {
        out.extend_from_slice(&v.to_be_bytes()); // 68: PCS illuminant
    }
    out.extend_from_slice(b"rune"); // 80: creator
    out.extend_from_slice(&[0u8; 44]); // 84: profile ID (unset in v2) + reserved
    debug_assert_eq!(out.len(), header_len);

    push_u32(&mut out, tag_count as u32);
    for (sig, off, len) in &table {
        out.extend_from_slice(sig);
        push_u32(&mut out, *off);
        push_u32(&mut out, *len);
    }
    out.extend_from_slice(&data);
    debug_assert_eq!(out.len(), total);
    out
}

/// Returns the cached embedded ICC output profile bytes for `cs`.
pub fn output_icc_profile(cs: ExportColorSpace) -> &'static [u8] {
    static SRGB: OnceLock<Vec<u8>> = OnceLock::new();
    static P3: OnceLock<Vec<u8>> = OnceLock::new();
    static ADOBE: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = match cs {
        ExportColorSpace::Srgb => &SRGB,
        ExportColorSpace::DisplayP3 => &P3,
        ExportColorSpace::AdobeRgb => &ADOBE,
    };
    cell.get_or_init(|| build_rgb_matrix_trc_profile(&RgbProfileSpec::for_color_space(cs)))
}

/// ICC.1 Annex B.4 APP2 marker identifier.
pub const JPEG_ICC_IDENT: &[u8; 12] = b"ICC_PROFILE\0";
/// Maximum ICC bytes per JPEG APP2 chunk (`65535 - 2 length - 14 header`).
pub const JPEG_ICC_CHUNK: usize = 65_519;

/// Embeds `icc` into a JPEG as one or more `APP2 ICC_PROFILE` segments.
pub fn jpeg_embed_icc(jpeg: &[u8], icc: &[u8]) -> Result<Vec<u8>, ContainerError> {
    let chunks: Vec<&[u8]> = icc.chunks(JPEG_ICC_CHUNK).collect();
    if chunks.is_empty() || chunks.len() > 255 {
        return Err(ContainerError("ICC profile size out of range".to_owned()));
    }
    let count = chunks.len() as u8;
    let payloads: Vec<Vec<u8>> = chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut p = Vec::with_capacity(14 + c.len());
            p.extend_from_slice(JPEG_ICC_IDENT);
            p.push(i as u8 + 1);
            p.push(count);
            p.extend_from_slice(c);
            p
        })
        .collect();
    let refs: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
    container::jpeg_insert_app_segments(jpeg, 0xE2, &refs)
}

/// Reassembles an ICC profile from JPEG `APP2 ICC_PROFILE` segments (inspection helper).
pub fn jpeg_extract_icc(jpeg: &[u8]) -> Option<Vec<u8>> {
    let segs = container::jpeg_list_segments(jpeg).ok()?;
    let mut parts: Vec<(u8, Vec<u8>)> = segs
        .into_iter()
        .filter(|(m, p)| *m == 0xE2 && p.len() >= 14 && &p[..12] == JPEG_ICC_IDENT)
        .map(|(_, p)| (p[12], p[14..].to_vec()))
        .collect();
    if parts.is_empty() {
        return None;
    }
    parts.sort_by_key(|(seq, _)| *seq);
    Some(parts.into_iter().flat_map(|(_, d)| d).collect())
}

/// Embeds `icc` into a PNG as an `iCCP` chunk (and drops any conflicting `sRGB`/`iCCP`).
pub fn png_embed_icc(png: &[u8], name: &str, icc: &[u8]) -> Result<Vec<u8>, ContainerError> {
    let mut keyword: Vec<u8> = name
        .bytes()
        .filter(|b| (0x20..=0x7E).contains(b))
        .take(79)
        .collect();
    if keyword.is_empty() {
        keyword.extend_from_slice(b"ICC");
    }
    let mut data = keyword;
    data.push(0); // keyword terminator
    data.push(0); // compression method 0 (zlib/deflate)
    data.extend_from_slice(&container::zlib_stored(icc));
    let cleaned = container::png_remove_chunks(png, &[*b"iCCP", *b"sRGB"])?;
    container::png_insert_chunk(&cleaned, *b"iCCP", &data)
}

/// Extracts the ICC profile from a PNG `iCCP` chunk written by [`png_embed_icc`].
pub fn png_extract_icc(png: &[u8]) -> Option<Vec<u8>> {
    let chunks = container::png_list_chunks(png).ok()?;
    let (_, range) = chunks.into_iter().find(|(ty, _)| ty == b"iCCP")?;
    let data = &png[range];
    let nul = data.iter().position(|&b| b == 0)?;
    container::zlib_stored_decode(data.get(nul + 2..)?)
}

/// TIFF tag number for an embedded ICC profile (`InterColorProfile`).
pub const TIFF_TAG_ICC: u16 = 34_675;

/// Injects the ICC output profile for `cs` into already-encoded `bytes` of `format`.
pub fn embed_icc_profile(
    bytes: &[u8],
    format: ExportFormat,
    cs: ExportColorSpace,
) -> Result<Vec<u8>, ContainerError> {
    let icc = output_icc_profile(cs);
    match format {
        ExportFormat::Jpeg { .. } => jpeg_embed_icc(bytes, icc),
        ExportFormat::Png8 | ExportFormat::Png16 => {
            png_embed_icc(bytes, RgbProfileSpec::for_color_space(cs).description, icc)
        }
        ExportFormat::Tiff16 => {
            container::tiff_set_ifd0_tag(bytes, TIFF_TAG_ICC, TIFF_TYPE_UNDEFINED, icc)
        }
        ExportFormat::WebP => container::webp_insert_chunk(
            bytes,
            *b"ICCP",
            icc,
            WEBP_FLAG_ICC,
            WebpPlacement::BeforeImage,
        ),
        ExportFormat::Psd8 | ExportFormat::Psd16 => {
            crate::psd::psd_set_image_resource(bytes, crate::psd::PSD_RESOURCE_ICC, icc)
                .map_err(|e| ContainerError(e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be32(b: &[u8], off: usize) -> u32 {
        u32::from_be_bytes(b[off..off + 4].try_into().unwrap())
    }

    fn tag<'a>(icc: &'a [u8], sig: &[u8; 4]) -> &'a [u8] {
        let n = be32(icc, 128) as usize;
        for i in 0..n {
            let e = 132 + i * 12;
            if &icc[e..e + 4] == sig {
                let off = be32(icc, e + 4) as usize;
                let len = be32(icc, e + 8) as usize;
                return &icc[off..off + len];
            }
        }
        panic!("tag {sig:?} missing");
    }

    fn xyz(t: &[u8]) -> [f64; 3] {
        assert_eq!(&t[..4], b"XYZ ");
        [0, 1, 2].map(|i| {
            i32::from_be_bytes(t[8 + i * 4..12 + i * 4].try_into().unwrap()) as f64 / 65_536.0
        })
    }

    #[test]
    fn profiles_have_valid_header_and_tag_table() {
        for cs in ExportColorSpace::ALL {
            let icc = output_icc_profile(cs);
            assert_eq!(be32(icc, 0) as usize, icc.len(), "{cs:?} size field");
            assert_eq!(&icc[36..40], b"acsp");
            assert_eq!(&icc[12..16], b"mntr");
            assert_eq!(&icc[16..20], b"RGB ");
            assert_eq!(&icc[20..24], b"XYZ ");
            assert_eq!(be32(icc, 8), 0x0210_0000);
            let n = be32(icc, 128) as usize;
            assert_eq!(n, 9);
            for i in 0..n {
                let e = 132 + i * 12;
                let off = be32(icc, e + 4) as usize;
                let len = be32(icc, e + 8) as usize;
                assert_eq!(off % 4, 0, "tag offsets 4-byte aligned");
                assert!(off + len <= icc.len());
            }
            for sig in [
                b"desc", b"cprt", b"wtpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC",
            ] {
                let _ = tag(icc, sig);
            }
            // Colorants sum exactly to the D50 white point.
            let w = xyz(tag(icc, b"wtpt"));
            let r = xyz(tag(icc, b"rXYZ"));
            let g = xyz(tag(icc, b"gXYZ"));
            let b = xyz(tag(icc, b"bXYZ"));
            for c in 0..3 {
                assert!(
                    (r[c] + g[c] + b[c] - w[c]).abs() < 1e-9,
                    "{cs:?} channel {c}"
                );
            }
        }
    }

    #[test]
    fn colorants_match_published_d50_values() {
        let srgb_r = xyz(tag(output_icc_profile(ExportColorSpace::Srgb), b"rXYZ"));
        for (a, b) in srgb_r.iter().zip([0.4361, 0.2225, 0.0139]) {
            assert!((a - b).abs() < 1.5e-3, "sRGB rXYZ {srgb_r:?}");
        }
        let adobe = output_icc_profile(ExportColorSpace::AdobeRgb);
        let ar = xyz(tag(adobe, b"rXYZ"));
        let ag = xyz(tag(adobe, b"gXYZ"));
        let ab = xyz(tag(adobe, b"bXYZ"));
        for (a, b) in ar.iter().zip([0.6097, 0.3111, 0.0195]) {
            assert!((a - b).abs() < 1.5e-3, "Adobe rXYZ {ar:?}");
        }
        for (a, b) in ag.iter().zip([0.2053, 0.6257, 0.0609]) {
            assert!((a - b).abs() < 1.5e-3, "Adobe gXYZ {ag:?}");
        }
        for (a, b) in ab.iter().zip([0.1492, 0.0632, 0.7446]) {
            assert!((a - b).abs() < 1.5e-3, "Adobe bXYZ {ab:?}");
        }
        // Adobe RGB TRC is a single u8Fixed8 gamma entry of exactly 563/256.
        let trc = tag(adobe, b"rTRC");
        assert_eq!(&trc[..4], b"curv");
        assert_eq!(be32(trc, 8), 1);
        assert_eq!(u16::from_be_bytes([trc[12], trc[13]]), 563);
        let srgb_trc = tag(output_icc_profile(ExportColorSpace::Srgb), b"gTRC");
        assert_eq!(be32(srgb_trc, 8), 1024);
    }

    #[test]
    fn adobe_rgb_matrix_matches_primaries_derivation() {
        let s = rgb_to_xyz_matrix(SRGB_PRIMARIES, D65_XY);
        let a = rgb_to_xyz_matrix(ADOBE_RGB_PRIMARIES, D65_XY);
        let m = mat3_mul(mat3_inv(a), s);
        for (i, basis) in [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .iter()
            .enumerate()
        {
            let got = linear_srgb_to_adobe_rgb(*basis);
            for row in 0..3 {
                assert!(
                    (got[row] as f64 - m[row][i]).abs() < 2e-6,
                    "row {row} col {i}: {} vs {}",
                    got[row],
                    m[row][i]
                );
            }
        }
        // Neutrals stay neutral; pure sRGB red lands inside Adobe RGB at known coordinates.
        let gray = linear_srgb_to_adobe_rgb([0.18, 0.18, 0.18]);
        assert!(gray.iter().all(|v| (v - 0.18).abs() < 1e-6));
        let red = linear_srgb_to_adobe_rgb([1.0, 0.0, 0.0]);
        assert!((red[0] - 0.715_13).abs() < 1e-4 && red[1] == 0.0 && red[2] == 0.0);
        // 18% gray encodes with the 563/256 gamma.
        let enc = adobe_rgb_encode(0.18);
        assert!((enc - 0.18f32.powf(256.0 / 563.0)).abs() < 1e-6);
        assert!((adobe_rgb_decode(enc) - 0.18).abs() < 1e-5);
    }

    #[test]
    fn jpeg_icc_chunking_round_trips_large_profiles() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9];
        let big: Vec<u8> = (0..150_000u32).map(|i| (i % 253) as u8).collect();
        let out = jpeg_embed_icc(&jpeg, &big).unwrap();
        let segs = container::jpeg_list_segments(&out).unwrap();
        let app2: Vec<_> = segs.iter().filter(|(m, _)| *m == 0xE2).collect();
        assert_eq!(app2.len(), 3);
        assert!(app2.iter().all(|(_, p)| p.len() <= 65_533));
        assert_eq!(app2[0].1[12..14], [1, 3]);
        assert_eq!(jpeg_extract_icc(&out).unwrap(), big);
    }
}
