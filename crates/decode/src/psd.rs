//! Pure-Rust flattened Adobe Photoshop (`.psd`, version 1) writer.
//!
//! Emits a single composite RGB image (no layers) with:
//! - the 26-byte `8BPS` header (3 channels, depth 8 or 16, color mode 3 = RGB),
//! - an empty color-mode-data section,
//! - an image-resources section (`8BIM` blocks; ICC profile = `1039`, XMP = `1060`
//!   are injected afterwards by [`psd_set_image_resource`] so the shared
//!   `finish_encoded` → `embed_source_metadata_bytes` pipeline stays format-agnostic),
//! - an empty layer & mask information section,
//! - planar image data: PackBits RLE (`compression = 1`, per-row `u16` byte counts) for
//!   8-bit, raw big-endian (`compression = 0`) for 16-bit.
//!
//! Pixel values are produced by `export::render_export_quantized` exactly like
//! PNG/TIFF exports; this module only containerises them.

/// Maximum PSD (v1) canvas edge in pixels. Larger images need PSB or TIFF.
pub const PSD_MAX_DIMENSION: u32 = 30_000;

/// Image resource ID for an embedded ICC profile.
pub const PSD_RESOURCE_ICC: u16 = 1039;

/// Image resource ID for an embedded XMP packet.
pub const PSD_RESOURCE_XMP: u16 = 1060;

const PSD_SIG: &[u8; 4] = b"8BPS";
const RES_SIG: &[u8; 4] = b"8BIM";
const HEADER_LEN: usize = 26;
const CHANNELS: usize = 3;

/// Errors produced while encoding or editing a PSD buffer.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum PsdError {
    #[error(
        "PSD export supports at most {max}×{max} px (got {width}×{height}); export TIFF 16-bit instead"
    )]
    TooLarge { width: u32, height: u32, max: u32 },
    #[error("PSD export requires non-zero dimensions")]
    Empty,
    #[error("PSD sample buffer length {got} does not match {width}×{height}×3")]
    BufferMismatch { got: usize, width: u32, height: u32 },
    #[error("Malformed PSD structure: {0}")]
    Malformed(&'static str),
}

/// Rejects canvases outside the PSD v1 `1..=30000` edge limit.
pub fn check_psd_dimensions(width: u32, height: u32) -> Result<(), PsdError> {
    if width == 0 || height == 0 {
        return Err(PsdError::Empty);
    }
    if width > PSD_MAX_DIMENSION || height > PSD_MAX_DIMENSION {
        return Err(PsdError::TooLarge {
            width,
            height,
            max: PSD_MAX_DIMENSION,
        });
    }
    Ok(())
}

fn header(width: u32, height: u32, depth: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + 12);
    out.extend_from_slice(PSD_SIG);
    out.extend_from_slice(&1u16.to_be_bytes()); // version 1 (PSD, not PSB)
    out.extend_from_slice(&[0u8; 6]); // reserved
    out.extend_from_slice(&(CHANNELS as u16).to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&depth.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes()); // color mode: RGB
    out.extend_from_slice(&0u32.to_be_bytes()); // color mode data: empty
    out.extend_from_slice(&0u32.to_be_bytes()); // image resources: empty (filled later)
    out.extend_from_slice(&0u32.to_be_bytes()); // layer & mask info: empty
    out
}

/// PackBits-compresses one scanline (Apple / TIFF / PSD flavour).
pub fn packbits_encode(row: &[u8], out: &mut Vec<u8>) {
    let n = row.len();
    let mut i = 0;
    while i < n {
        // Run of identical bytes?
        let mut run = 1;
        while i + run < n && run < 128 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 2 {
            out.push((1i16 - run as i16) as i8 as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        // Literal span until the next run of >= 2 (or 128 bytes).
        let start = i;
        i += 1;
        while i < n && i - start < 128 {
            if i + 1 < n && row[i] == row[i + 1] {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

/// Decodes a PackBits stream (used by tests and the verification reader).
pub fn packbits_decode(src: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(expected);
    let mut i = 0;
    while i < src.len() && out.len() < expected {
        let h = src[i] as i8;
        i += 1;
        if h >= 0 {
            let len = h as usize + 1;
            out.extend_from_slice(src.get(i..i + len)?);
            i += len;
        } else if h != -128 {
            let len = (1 - h as isize) as usize;
            let b = *src.get(i)?;
            i += 1;
            out.extend(std::iter::repeat_n(b, len));
        }
    }
    (out.len() == expected).then_some(out)
}

/// Encodes interleaved 8-bit RGB samples as a flattened PackBits-compressed PSD.
pub fn encode_psd8(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, PsdError> {
    check_psd_dimensions(width, height)?;
    let (w, h) = (width as usize, height as usize);
    if rgb.len() != w * h * CHANNELS {
        return Err(PsdError::BufferMismatch {
            got: rgb.len(),
            width,
            height,
        });
    }
    let mut out = header(width, height, 8);
    out.extend_from_slice(&1u16.to_be_bytes()); // compression: RLE
    let counts_at = out.len();
    out.resize(counts_at + h * CHANNELS * 2, 0);
    let mut row = vec![0u8; w];
    let mut packed = Vec::with_capacity(w + w / 128 + 2);
    for c in 0..CHANNELS {
        for y in 0..h {
            for (x, v) in row.iter_mut().enumerate() {
                *v = rgb[(y * w + x) * CHANNELS + c];
            }
            packed.clear();
            packbits_encode(&row, &mut packed);
            let len = u16::try_from(packed.len())
                .map_err(|_| PsdError::Malformed("RLE scanline exceeds 65535 bytes"))?;
            let slot = counts_at + (c * h + y) * 2;
            out[slot..slot + 2].copy_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&packed);
        }
    }
    Ok(out)
}

/// Encodes interleaved 16-bit RGB samples as a flattened raw big-endian PSD.
pub fn encode_psd16(width: u32, height: u32, rgb: &[u16]) -> Result<Vec<u8>, PsdError> {
    check_psd_dimensions(width, height)?;
    let (w, h) = (width as usize, height as usize);
    if rgb.len() != w * h * CHANNELS {
        return Err(PsdError::BufferMismatch {
            got: rgb.len(),
            width,
            height,
        });
    }
    let mut out = header(width, height, 16);
    out.reserve(2 + rgb.len() * 2);
    out.extend_from_slice(&0u16.to_be_bytes()); // compression: raw
    for c in 0..CHANNELS {
        for px in rgb.as_chunks::<CHANNELS>().0 {
            out.extend_from_slice(&px[c].to_be_bytes());
        }
    }
    Ok(out)
}

fn be16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(off..off + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

/// Returns `(start, len)` of the image-resources payload (after its length field).
fn resources_range(psd: &[u8]) -> Result<(usize, usize), PsdError> {
    if psd.len() < HEADER_LEN || &psd[..4] != PSD_SIG || be16(psd, 4) != Some(1) {
        return Err(PsdError::Malformed("not a PSD v1 buffer"));
    }
    let cm_len = be32(psd, HEADER_LEN).ok_or(PsdError::Malformed("truncated header"))? as usize;
    let res_len_at = HEADER_LEN + 4 + cm_len;
    let res_len = be32(psd, res_len_at).ok_or(PsdError::Malformed("truncated resources"))? as usize;
    let start = res_len_at + 4;
    if start + res_len > psd.len() {
        return Err(PsdError::Malformed("resources section overruns buffer"));
    }
    Ok((start, res_len))
}

/// Iterates `(id, data)` image resource blocks.
pub fn psd_image_resources(psd: &[u8]) -> Result<Vec<(u16, Vec<u8>)>, PsdError> {
    let (start, len) = resources_range(psd)?;
    let sec = &psd[start..start + len];
    let mut out = Vec::new();
    let mut p = 0;
    while p < sec.len() {
        let bad = PsdError::Malformed("truncated image resource block");
        if sec.get(p..p + 4) != Some(RES_SIG.as_slice()) {
            return Err(PsdError::Malformed("bad image resource signature"));
        }
        let id = be16(sec, p + 4).ok_or(bad.clone())?;
        let name_len = *sec.get(p + 6).ok_or(bad.clone())? as usize;
        let name_total = (1 + name_len + 1) & !1;
        let size_at = p + 6 + name_total;
        let size = be32(sec, size_at).ok_or(bad.clone())? as usize;
        let data_at = size_at + 4;
        let data = sec.get(data_at..data_at + size).ok_or(bad)?.to_vec();
        out.push((id, data));
        p = data_at + ((size + 1) & !1);
    }
    Ok(out)
}

/// Inserts (or replaces) image resource `id` with `data`, rewriting the section length.
pub fn psd_set_image_resource(psd: &[u8], id: u16, data: &[u8]) -> Result<Vec<u8>, PsdError> {
    let (start, len) = resources_range(psd)?;
    if u32::try_from(data.len()).is_err() {
        return Err(PsdError::Malformed("resource too large"));
    }
    let mut blocks = psd_image_resources(psd)?;
    blocks.retain(|(rid, _)| *rid != id);
    blocks.push((id, data.to_vec()));
    blocks.sort_by_key(|(rid, _)| *rid);
    let mut sec = Vec::new();
    for (rid, d) in &blocks {
        sec.extend_from_slice(RES_SIG);
        sec.extend_from_slice(&rid.to_be_bytes());
        sec.extend_from_slice(&[0, 0]); // empty Pascal name, padded to even
        sec.extend_from_slice(&(d.len() as u32).to_be_bytes());
        sec.extend_from_slice(d);
        if d.len() % 2 == 1 {
            sec.push(0);
        }
    }
    let sec_len =
        u32::try_from(sec.len()).map_err(|_| PsdError::Malformed("resources section too large"))?;
    let mut out = Vec::with_capacity(psd.len() - len + sec.len());
    out.extend_from_slice(&psd[..start - 4]);
    out.extend_from_slice(&sec_len.to_be_bytes());
    out.extend_from_slice(&sec);
    out.extend_from_slice(&psd[start + len..]);
    Ok(out)
}

/// Returns image resource `id`'s payload, if present.
pub fn psd_find_image_resource(psd: &[u8], id: u16) -> Option<Vec<u8>> {
    psd_image_resources(psd)
        .ok()?
        .into_iter()
        .find(|(rid, _)| *rid == id)
        .map(|(_, d)| d)
}

/// Minimal decoded flattened PSD (verification / test reader).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPsd {
    pub width: u32,
    pub height: u32,
    pub depth: u16,
    pub channels: u16,
    pub color_mode: u16,
    pub compression: u16,
    /// Interleaved RGB samples widened to `u16` (8-bit values stay `0..=255`).
    pub samples: Vec<u16>,
}

/// Parses a flattened 3-channel RGB PSD written by this module (raw or RLE).
pub fn decode_psd(psd: &[u8]) -> Result<DecodedPsd, PsdError> {
    let (res_start, res_len) = resources_range(psd)?;
    let bad = PsdError::Malformed("truncated PSD");
    let channels = be16(psd, 12).ok_or(bad.clone())?;
    let height = be32(psd, 14).ok_or(bad.clone())?;
    let width = be32(psd, 18).ok_or(bad.clone())?;
    let depth = be16(psd, 22).ok_or(bad.clone())?;
    let color_mode = be16(psd, 24).ok_or(bad.clone())?;
    if channels as usize != CHANNELS || color_mode != 3 || !(depth == 8 || depth == 16) {
        return Err(PsdError::Malformed("unsupported channel/depth/mode"));
    }
    let lm_at = res_start + res_len;
    let lm_len = be32(psd, lm_at).ok_or(bad.clone())? as usize;
    let img_at = lm_at + 4 + lm_len;
    let compression = be16(psd, img_at).ok_or(bad.clone())?;
    let (w, h) = (width as usize, height as usize);
    let mut samples = vec![0u16; w * h * CHANNELS];
    let mut p = img_at + 2;
    match (compression, depth) {
        (0, _) => {
            let bps = depth as usize / 8;
            for c in 0..CHANNELS {
                for i in 0..w * h {
                    let v = if bps == 1 {
                        *psd.get(p).ok_or(bad.clone())? as u16
                    } else {
                        be16(psd, p).ok_or(bad.clone())?
                    };
                    samples[i * CHANNELS + c] = v;
                    p += bps;
                }
            }
        }
        (1, 8) => {
            let counts_at = p;
            p += h * CHANNELS * 2;
            for c in 0..CHANNELS {
                for y in 0..h {
                    let n = be16(psd, counts_at + (c * h + y) * 2).ok_or(bad.clone())? as usize;
                    let row = packbits_decode(psd.get(p..p + n).ok_or(bad.clone())?, w)
                        .ok_or(PsdError::Malformed("bad PackBits row"))?;
                    for (x, v) in row.into_iter().enumerate() {
                        samples[(y * w + x) * CHANNELS + c] = v as u16;
                    }
                    p += n;
                }
            }
        }
        _ => return Err(PsdError::Malformed("unsupported compression")),
    }
    Ok(DecodedPsd {
        width,
        height,
        depth,
        channels,
        color_mode,
        compression,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packbits_roundtrips_runs_literals_and_edges() {
        let mut cases: Vec<Vec<u8>> = vec![
            vec![],
            vec![7],
            vec![1, 1],
            vec![1, 2],
            vec![9; 300],
            (0..=255u8).collect(),
            (0..1000).map(|i| ((i / 3) % 7) as u8).collect(),
        ];
        cases.push(
            (0..513)
                .map(|i| if i % 130 < 2 { 5 } else { i as u8 })
                .collect(),
        );
        for row in cases {
            let mut enc = Vec::new();
            packbits_encode(&row, &mut enc);
            assert_eq!(packbits_decode(&enc, row.len()).as_deref(), Some(&row[..]));
        }
        let mut enc = Vec::new();
        packbits_encode(&[42; 128], &mut enc);
        assert_eq!(enc, vec![0x81, 42], "128-run is a single packet");
    }

    #[test]
    fn psd8_header_sections_and_rle_pixels_parse() {
        let (w, h) = (37u32, 5u32);
        let rgb: Vec<u8> = (0..w * h * 3)
            .map(|i| if i % 11 < 6 { 200 } else { (i * 7) as u8 })
            .collect();
        let psd = encode_psd8(w, h, &rgb).unwrap();
        assert_eq!(&psd[..4], b"8BPS");
        assert_eq!(be16(&psd, 4), Some(1));
        assert_eq!(&psd[6..12], &[0; 6]);
        assert_eq!(be16(&psd, 12), Some(3));
        assert_eq!(be32(&psd, 14), Some(h));
        assert_eq!(be32(&psd, 18), Some(w));
        assert_eq!(be16(&psd, 22), Some(8));
        assert_eq!(be16(&psd, 24), Some(3));
        assert_eq!(be32(&psd, 26), Some(0), "empty color mode data");
        assert_eq!(be32(&psd, 30), Some(0), "empty image resources");
        assert_eq!(be32(&psd, 34), Some(0), "empty layer & mask info");
        assert_eq!(be16(&psd, 38), Some(1), "RLE compression");
        let d = decode_psd(&psd).unwrap();
        assert_eq!((d.width, d.height, d.depth, d.compression), (w, h, 8, 1));
        assert_eq!(d.samples, rgb.iter().map(|&v| v as u16).collect::<Vec<_>>());
    }

    #[test]
    fn psd16_is_raw_planar_big_endian() {
        let rgb: Vec<u16> = vec![0x1234, 0xABCD, 0x0001, 0xFFFF, 0x8000, 0x00FF];
        let psd = encode_psd16(2, 1, &rgb).unwrap();
        assert_eq!(be16(&psd, 22), Some(16));
        assert_eq!(be16(&psd, 38), Some(0), "raw compression");
        // Planar: R0 R1 G0 G1 B0 B1, each big-endian.
        assert_eq!(
            &psd[40..52],
            &[
                0x12, 0x34, 0xFF, 0xFF, 0xAB, 0xCD, 0x80, 0x00, 0x00, 0x01, 0x00, 0xFF
            ]
        );
        assert_eq!(psd.len(), 40 + 12);
        assert_eq!(decode_psd(&psd).unwrap().samples, rgb);
    }

    #[test]
    fn image_resources_insert_replace_and_pad() {
        let psd = encode_psd8(2, 2, &[10; 12]).unwrap();
        let with_icc = psd_set_image_resource(&psd, PSD_RESOURCE_ICC, &[1, 2, 3]).unwrap();
        let both = psd_set_image_resource(&with_icc, PSD_RESOURCE_XMP, b"<x/>").unwrap();
        let res = psd_image_resources(&both).unwrap();
        assert_eq!(
            res,
            vec![
                (PSD_RESOURCE_ICC, vec![1, 2, 3]),
                (PSD_RESOURCE_XMP, b"<x/>".to_vec())
            ]
        );
        // 1039: 4+2+2+4+3(+1 pad)=16; 1060: 4+2+2+4+4=16.
        assert_eq!(be32(&both, 30), Some(32));
        let replaced = psd_set_image_resource(&both, PSD_RESOURCE_ICC, &[9; 4]).unwrap();
        assert_eq!(
            psd_find_image_resource(&replaced, PSD_RESOURCE_ICC),
            Some(vec![9; 4])
        );
        assert_eq!(decode_psd(&replaced).unwrap().samples, vec![10; 12]);
    }

    #[test]
    fn rejects_oversized_and_mismatched_canvases() {
        assert!(matches!(
            encode_psd8(30_001, 1, &[]),
            Err(PsdError::TooLarge { .. })
        ));
        assert!(matches!(
            encode_psd16(1, 30_001, &[]),
            Err(PsdError::TooLarge { .. })
        ));
        assert!(check_psd_dimensions(30_000, 30_000).is_ok());
        assert_eq!(check_psd_dimensions(0, 4), Err(PsdError::Empty));
        let msg = PsdError::TooLarge {
            width: 40_000,
            height: 10,
            max: PSD_MAX_DIMENSION,
        }
        .to_string();
        assert!(msg.contains("TIFF"), "{msg}");
        assert!(matches!(
            encode_psd8(2, 2, &[0; 5]),
            Err(PsdError::BufferMismatch { .. })
        ));
    }

    #[test]
    fn end_to_end_psd_export_matches_tiff_png_pixels_and_embeds_icc_xmp() {
        use crate::export::export_image_with_options;
        use crate::export::{ExportColorSpace, ExportFormat, ExportOptions};
        use crate::export_output::test_support::{gradient_image, temp_dir};
        use image::GenericImageView;
        use rune_editor_core::{DevelopRecipe, PhotoMeta};

        let dir = temp_dir("psd_e2e");
        // Source with descriptive metadata so the XMP resource is written.
        let src = dir.join("src.jpg");
        std::fs::write(&src, b"placeholder").unwrap();
        let mut meta = PhotoMeta::default();
        meta.iptc.title = "Layered".into();
        meta.save_sidecar_in_place(&src).unwrap();
        let mut img = gradient_image(48, 20);
        img.source_path = Some(src.clone());
        let recipe = DevelopRecipe {
            exposure: 0.4,
            ..DevelopRecipe::default()
        };
        let opts = |format| ExportOptions {
            format,
            color_space: ExportColorSpace::AdobeRgb,
            ..ExportOptions::default()
        };
        let export = |name: &str, format| {
            let dest = dir.join(name);
            export_image_with_options(&img, &recipe, &dest, &opts(format)).unwrap();
            std::fs::read(&dest).unwrap()
        };

        let psd16 = export("o16.psd", ExportFormat::Psd16);
        let tif = export("o16.tif", ExportFormat::Tiff16);
        let d16 = decode_psd(&psd16).unwrap();
        assert_eq!(
            (d16.width, d16.height, d16.depth, d16.compression),
            (48, 20, 16, 0)
        );
        let t = image::load_from_memory(&tif).unwrap().to_rgb16();
        assert_eq!(d16.samples, t.into_raw(), "PSD16 pixels == TIFF16 pixels");

        let psd8 = export("o8.psd", ExportFormat::Psd8);
        let png = export("o8.png", ExportFormat::Png8);
        let d8 = decode_psd(&psd8).unwrap();
        assert_eq!((d8.depth, d8.compression), (8, 1));
        let p = image::load_from_memory(&png).unwrap();
        assert_eq!(p.dimensions(), (48, 20));
        let p: Vec<u16> = p.to_rgb8().into_raw().into_iter().map(u16::from).collect();
        assert_eq!(d8.samples, p, "PSD8 pixels == PNG8 pixels");

        for bytes in [&psd8, &psd16] {
            let icc = psd_find_image_resource(bytes, PSD_RESOURCE_ICC).expect("ICC 1039");
            assert_eq!(
                icc,
                crate::icc_embed::output_icc_profile(ExportColorSpace::AdobeRgb)
            );
            let xmp = crate::xmp::extract_xmp_bytes(bytes).expect("XMP 1060");
            let parsed = rune_editor_core::xmp::parse_xmp(&xmp).unwrap();
            assert_eq!(parsed.iptc.title, "Layered");
            assert_eq!(
                psd_find_image_resource(bytes, PSD_RESOURCE_XMP).map(|x| x.len()),
                Some(xmp.len())
            );
        }

        // strip_metadata drops XMP but keeps ICC; embed_icc=false drops ICC.
        let dest = dir.join("bare.psd");
        let bare = ExportOptions {
            strip_metadata: true,
            embed_icc: false,
            ..opts(ExportFormat::Psd8)
        };
        export_image_with_options(&img, &recipe, &dest, &bare).unwrap();
        let bytes = std::fs::read(&dest).unwrap();
        assert_eq!(psd_image_resources(&bytes).unwrap(), vec![]);
        assert_eq!(decode_psd(&bytes).unwrap().samples, d8.samples);

        // Oversized canvases are rejected before any file (or temp dotfile) is written.
        let wide = gradient_image(PSD_MAX_DIMENSION + 1, 1);
        let dest = dir.join("wide.psd");
        let err = export_image_with_options(&wide, &recipe, &dest, &opts(ExportFormat::Psd16))
            .unwrap_err()
            .to_string();
        assert!(err.contains("30000") && err.contains("TIFF"), "{err}");
        assert!(!dest.exists());
        assert!(
            std::fs::read_dir(&dir).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".wide")),
            "no temp dotfile left behind"
        );
        assert_eq!(ExportFormat::Psd8.extension(), "psd");
        assert_eq!(
            serde_json::to_string(&ExportFormat::Psd16).unwrap(),
            "\"psd16\""
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
