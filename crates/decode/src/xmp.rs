//! Post-encode XMP metadata embedding for exported JPEG / PNG / TIFF files.
//!
//! - JPEG: APP1 segment `http://ns.adobe.com/xap/1.0/\0` + packet, inserted after SOI / APP0.
//! - PNG:  uncompressed `iTXt` chunk keyword `XML:com.adobe.xmp`, inserted after `IHDR`.
//! - TIFF: tag `700` (`XMLPacket`, type `UNDEFINED`) added by appending a rewritten IFD0
//!   (entries kept sorted) and repointing the header — existing strip data is left in place.
//!
//! WebP output is left unchanged. Embedding honours `ExportOptions::strip_metadata` and is
//! best-effort: a structural mismatch leaves the encoded file untouched rather than failing
//! the export. These helpers are self-contained (no shared container module) so they can be
//! deduplicated with ICC embedding later.

use std::path::Path;

use rune_editor_core::PhotoMeta;
use rune_editor_core::xmp::{XmpData, build_xmp_packet, load_xmp_sidecar, photo_meta_from_xmp};

use crate::export::ExportOptions;

/// APP1 namespace header for XMP in JPEG.
pub const JPEG_XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// PNG `iTXt` keyword for XMP.
pub const PNG_XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";
/// TIFF `XMLPacket` tag.
pub const TIFF_XMP_TAG: u16 = 700;

const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
/// Max XMP payload in one JPEG APP1 segment (65535 - 2 length bytes - 29 header bytes).
const JPEG_MAX_PACKET: usize = 65_535 - 2 - 29;

/// Errors from structural container injection.
#[derive(Debug, PartialEq, Eq)]
pub enum XmpEmbedError {
    UnsupportedContainer,
    Malformed(&'static str),
    PacketTooLarge,
}

impl std::fmt::Display for XmpEmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedContainer => write!(f, "unsupported container for XMP embedding"),
            Self::Malformed(m) => write!(f, "malformed container: {m}"),
            Self::PacketTooLarge => write!(f, "XMP packet too large for container"),
        }
    }
}

impl std::error::Error for XmpEmbedError {}

/// Inserts an XMP APP1 segment into a baseline JPEG (after SOI and any APP0/JFIF segment),
/// dropping any pre-existing XMP APP1 segment.
pub fn embed_xmp_jpeg(src: &[u8], packet: &str) -> Result<Vec<u8>, XmpEmbedError> {
    if src.len() < 4 || src[0] != 0xFF || src[1] != 0xD8 {
        return Err(XmpEmbedError::UnsupportedContainer);
    }
    let pkt = packet.as_bytes();
    if pkt.len() > JPEG_MAX_PACKET {
        return Err(XmpEmbedError::PacketTooLarge);
    }
    let seg_len = 2 + JPEG_XMP_HEADER.len() + pkt.len();
    let mut out = Vec::with_capacity(src.len() + seg_len + 2);
    out.extend_from_slice(&src[..2]);
    let mut pos = 2;
    let mut inserted = false;
    // Walk marker segments up to SOS; keep APP0 first, insert XMP right after it.
    while pos + 4 <= src.len() && src[pos] == 0xFF {
        let marker = src[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = usize::from(u16::from_be_bytes([src[pos + 2], src[pos + 3]]));
        if len < 2 || pos + 2 + len > src.len() {
            return Err(XmpEmbedError::Malformed("JPEG segment length"));
        }
        let seg = &src[pos..pos + 2 + len];
        let is_xmp = marker == 0xE1 && seg[4..].starts_with(JPEG_XMP_HEADER);
        if marker != 0xE0 && !inserted {
            push_jpeg_xmp(&mut out, pkt, seg_len);
            inserted = true;
        }
        if !is_xmp {
            out.extend_from_slice(seg);
        }
        pos += 2 + len;
    }
    if !inserted {
        push_jpeg_xmp(&mut out, pkt, seg_len);
    }
    out.extend_from_slice(&src[pos..]);
    Ok(out)
}

fn push_jpeg_xmp(out: &mut Vec<u8>, pkt: &[u8], seg_len: usize) {
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&(seg_len as u16).to_be_bytes());
    out.extend_from_slice(JPEG_XMP_HEADER);
    out.extend_from_slice(pkt);
}

fn crc32(data: &[&[u8]]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for part in data {
        for &b in *part {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
    }
    !crc
}

/// Inserts an uncompressed `iTXt` XMP chunk right after `IHDR`, replacing any existing one.
pub fn embed_xmp_png(src: &[u8], packet: &str) -> Result<Vec<u8>, XmpEmbedError> {
    if src.len() < 8 || &src[..8] != PNG_SIG {
        return Err(XmpEmbedError::UnsupportedContainer);
    }
    let mut data = Vec::with_capacity(packet.len() + PNG_XMP_KEYWORD.len() + 5);
    data.extend_from_slice(PNG_XMP_KEYWORD);
    data.extend_from_slice(&[0, 0, 0, 0, 0]); // NUL, compression flag, method, empty lang NUL, empty translated NUL
    data.extend_from_slice(packet.as_bytes());
    if data.len() > 0x7FFF_FFFF {
        return Err(XmpEmbedError::PacketTooLarge);
    }
    let mut chunk = Vec::with_capacity(data.len() + 12);
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(b"iTXt");
    chunk.extend_from_slice(&data);
    chunk.extend_from_slice(&crc32(&[b"iTXt", &data]).to_be_bytes());

    let mut out = Vec::with_capacity(src.len() + chunk.len());
    out.extend_from_slice(PNG_SIG);
    let mut pos = 8;
    let mut inserted = false;
    while pos + 12 <= src.len() {
        let len = u32::from_be_bytes([src[pos], src[pos + 1], src[pos + 2], src[pos + 3]]) as usize;
        let end = pos
            .checked_add(12)
            .and_then(|v| v.checked_add(len))
            .filter(|&e| e <= src.len())
            .ok_or(XmpEmbedError::Malformed("PNG chunk length"))?;
        let ty = &src[pos + 4..pos + 8];
        let body = &src[pos + 8..pos + 8 + len];
        let is_xmp = ty == b"iTXt"
            && body.starts_with(PNG_XMP_KEYWORD)
            && body.get(PNG_XMP_KEYWORD.len()) == Some(&0);
        if !is_xmp {
            out.extend_from_slice(&src[pos..end]);
        }
        if ty == b"IHDR" && !inserted {
            out.extend_from_slice(&chunk);
            inserted = true;
        }
        pos = end;
        if ty == b"IEND" {
            break;
        }
    }
    if !inserted {
        return Err(XmpEmbedError::Malformed("PNG missing IHDR"));
    }
    Ok(out)
}

/// Adds tag 700 (`XMLPacket`) to IFD0 of a classic (non-Big) TIFF by appending a rewritten,
/// sorted IFD0 plus the packet bytes and repointing the header's first-IFD offset.
pub fn embed_xmp_tiff(src: &[u8], packet: &str) -> Result<Vec<u8>, XmpEmbedError> {
    if src.len() < 8 {
        return Err(XmpEmbedError::UnsupportedContainer);
    }
    let le = match &src[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return Err(XmpEmbedError::UnsupportedContainer),
    };
    let rd16 = |b: &[u8]| {
        if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let rd32 = |b: &[u8]| {
        if le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        }
    };
    let wr16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let wr32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };

    let ifd_off = rd32(&src[4..8]) as usize;
    if ifd_off < 8 || ifd_off + 2 > src.len() {
        return Err(XmpEmbedError::Malformed("TIFF IFD0 offset"));
    }
    let count = usize::from(rd16(&src[ifd_off..]));
    let entries_end = ifd_off + 2 + count * 12;
    if count == 0 || entries_end + 4 > src.len() {
        return Err(XmpEmbedError::Malformed("TIFF IFD0 entries"));
    }
    let next_ifd = &src[entries_end..entries_end + 4];
    let mut entries: Vec<[u8; 12]> = (0..count)
        .map(|i| {
            let mut e = [0u8; 12];
            e.copy_from_slice(&src[ifd_off + 2 + i * 12..ifd_off + 14 + i * 12]);
            e
        })
        .filter(|e| rd16(&e[..2]) != TIFF_XMP_TAG)
        .collect();

    let pkt = packet.as_bytes();
    let mut out = src.to_vec();
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let pkt_off = out.len();
    out.extend_from_slice(pkt);
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let new_ifd_off = out.len();
    if new_ifd_off + 2 + (entries.len() + 1) * 12 + 4 > u32::MAX as usize {
        return Err(XmpEmbedError::PacketTooLarge);
    }
    let mut xmp_entry = [0u8; 12];
    xmp_entry[..2].copy_from_slice(&wr16(TIFF_XMP_TAG));
    xmp_entry[2..4].copy_from_slice(&wr16(7)); // UNDEFINED
    xmp_entry[4..8].copy_from_slice(&wr32(pkt.len() as u32));
    xmp_entry[8..12].copy_from_slice(&wr32(pkt_off as u32));
    entries.push(xmp_entry);
    entries.sort_by_key(|e| rd16(&e[..2]));

    out.extend_from_slice(&wr16(entries.len() as u16));
    for e in &entries {
        out.extend_from_slice(e);
    }
    out.extend_from_slice(next_ifd);
    out[4..8].copy_from_slice(&wr32(new_ifd_off as u32));
    Ok(out)
}

/// Embeds `packet` into an encoded image buffer, dispatching on its magic bytes.
pub fn embed_xmp_bytes(
    src: &[u8],
    packet_for: impl Fn(usize) -> String,
) -> Result<Vec<u8>, XmpEmbedError> {
    if src.starts_with(&[0xFF, 0xD8]) {
        // Prefer a padded packet; fall back to an unpadded one if APP1 would overflow.
        let padded = packet_for(2048);
        if padded.len() <= JPEG_MAX_PACKET {
            return embed_xmp_jpeg(src, &padded);
        }
        return embed_xmp_jpeg(src, &packet_for(0));
    }
    if src.starts_with(PNG_SIG) {
        return embed_xmp_png(src, &packet_for(2048));
    }
    if src.starts_with(b"II*\0") || src.starts_with(b"MM\0*") {
        return embed_xmp_tiff(src, &packet_for(2048));
    }
    if src.starts_with(b"8BPS") {
        return crate::psd::psd_set_image_resource(
            src,
            crate::psd::PSD_RESOURCE_XMP,
            packet_for(2048).as_bytes(),
        )
        .map_err(|_| XmpEmbedError::UnsupportedContainer);
    }
    Err(XmpEmbedError::UnsupportedContainer)
}

/// Loads the source photo's descriptive metadata (`.rune-edit.json`, else `<stem>.xmp`).
/// Returns `None` when the photo has no metadata worth embedding.
pub fn source_metadata(source: &Path) -> Option<PhotoMeta> {
    let meta = match PhotoMeta::load_sidecar(source) {
        Ok(Some(m)) => m,
        Ok(None) => photo_meta_from_xmp(load_xmp_sidecar(source).ok().flatten()?),
        Err(_) => return None,
    };
    let has_any = !meta.iptc.is_empty()
        || meta.rating > 0
        || meta.color_tag != rune_editor_core::ColorTag::None;
    has_any.then_some(meta)
}

/// Embeds the source photo's descriptive metadata (from its `.rune-edit.json`, else its
/// `<stem>.xmp`) as an XMP packet into already-encoded export bytes. Runs in memory right
/// after ICC embedding (`export_output::finish_encoded`), before the atomic temp write.
/// Honours `strip_metadata`, and never fails an export: on any problem (no metadata,
/// unsupported container, malformed structure) the encoded bytes are returned unchanged.
pub fn embed_source_metadata_bytes(
    encoded: Vec<u8>,
    source: Option<&Path>,
    options: &ExportOptions,
) -> Vec<u8> {
    if options.strip_metadata {
        return encoded;
    }
    let Some(meta) = source.and_then(source_metadata) else {
        return encoded;
    };
    let data = XmpData::from_meta(&meta);
    match embed_xmp_bytes(&encoded, |pad| build_xmp_packet(&data, pad)) {
        Ok(out) => out,
        Err(_) => encoded,
    }
}

/// Extracts an embedded XMP packet from a JPEG / PNG / TIFF buffer (used by tests and
/// `rd inspect`-style tooling). Bounded by `rune_editor_core::xmp::MAX_XMP_BYTES`.
pub fn extract_xmp_bytes(src: &[u8]) -> Option<String> {
    let max = rune_editor_core::xmp::MAX_XMP_BYTES;
    if src.starts_with(&[0xFF, 0xD8]) {
        let mut pos = 2;
        while pos + 4 <= src.len() && src[pos] == 0xFF {
            let marker = src[pos + 1];
            if marker == 0xDA {
                break;
            }
            let len = usize::from(u16::from_be_bytes([src[pos + 2], src[pos + 3]]));
            if len < 2 || pos + 2 + len > src.len() {
                return None;
            }
            let body = &src[pos + 4..pos + 2 + len];
            if marker == 0xE1 && body.starts_with(JPEG_XMP_HEADER) {
                return String::from_utf8(body[JPEG_XMP_HEADER.len()..].to_vec()).ok();
            }
            pos += 2 + len;
        }
        return None;
    }
    if src.starts_with(PNG_SIG) {
        let mut pos = 8;
        while pos + 12 <= src.len() {
            let len =
                u32::from_be_bytes([src[pos], src[pos + 1], src[pos + 2], src[pos + 3]]) as usize;
            let end = pos.checked_add(12)?.checked_add(len)?;
            if end > src.len() {
                return None;
            }
            let body = &src[pos + 8..pos + 8 + len];
            if &src[pos + 4..pos + 8] == b"iTXt" && body.starts_with(PNG_XMP_KEYWORD) {
                let text = body.get(PNG_XMP_KEYWORD.len() + 5..)?;
                if text.len() > max {
                    return None;
                }
                return String::from_utf8(text.to_vec()).ok();
            }
            pos = end;
        }
        return None;
    }
    if src.len() >= 8 && (src.starts_with(b"II*\0") || src.starts_with(b"MM\0*")) {
        let le = src[0] == b'I';
        let r16 = |b: &[u8]| {
            if le {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        };
        let r32 = |b: &[u8]| {
            if le {
                u32::from_le_bytes([b[0], b[1], b[2], b[3]])
            } else {
                u32::from_be_bytes([b[0], b[1], b[2], b[3]])
            }
        };
        let ifd = r32(&src[4..8]) as usize;
        let count = usize::from(r16(src.get(ifd..ifd + 2)?));
        for i in 0..count {
            let e = src.get(ifd + 2 + i * 12..ifd + 14 + i * 12)?;
            if r16(&e[..2]) == TIFF_XMP_TAG {
                let n = r32(&e[4..8]) as usize;
                let off = r32(&e[8..12]) as usize;
                if n > max {
                    return None;
                }
                return String::from_utf8(src.get(off..off.checked_add(n)?)?.to_vec()).ok();
            }
        }
    }
    if src.starts_with(b"8BPS") {
        let pkt = crate::psd::psd_find_image_resource(src, crate::psd::PSD_RESOURCE_XMP)?;
        if pkt.len() > max {
            return None;
        }
        return String::from_utf8(pkt).ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, ImageFormat, Rgb};
    use rune_editor_core::xmp::parse_xmp;

    fn encode(fmt: ImageFormat) -> Vec<u8> {
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_fn(8, 6, |x, y| Rgb([(x * 30) as u8, (y * 40) as u8, 128]));
        let mut cur = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cur, fmt).unwrap();
        cur.into_inner()
    }

    fn sample_packet(pad: usize) -> String {
        let mut meta = PhotoMeta::default();
        meta.iptc.title = "Embed <&> test".into();
        meta.iptc.creator = "Ada".into();
        meta.iptc.add_keyword("Places|Europe|Paris");
        meta.rating = 4;
        build_xmp_packet(&XmpData::from_meta(&meta), pad)
    }

    fn check_roundtrip(fmt: ImageFormat) {
        let src = encode(fmt);
        let out = embed_xmp_bytes(&src, sample_packet).unwrap();
        // Still decodes to identical pixels.
        let a = image::load_from_memory(&src).unwrap().to_rgb8();
        let b = image::load_from_memory(&out).unwrap().to_rgb8();
        assert_eq!(a.as_raw(), b.as_raw(), "{fmt:?} pixels changed");
        let pkt = extract_xmp_bytes(&out).expect("embedded packet");
        let d = parse_xmp(&pkt).unwrap();
        assert_eq!(d.iptc.title, "Embed <&> test");
        assert_eq!(d.iptc.keywords, vec!["Places|Europe|Paris"]);
        assert_eq!(d.rating, 4);
        // Re-embedding replaces the referenced packet (JPEG/PNG drop the old one entirely;
        // TIFF leaves the old bytes unreferenced, which is valid).
        let twice = embed_xmp_bytes(&out, sample_packet).unwrap();
        image::load_from_memory(&twice).unwrap();
        assert!(parse_xmp(&extract_xmp_bytes(&twice).unwrap()).is_ok());
        if fmt != ImageFormat::Tiff {
            assert_eq!(
                twice.windows(9).filter(|w| w == b"<x:xmpmet").count(),
                1,
                "{fmt:?} duplicated packet"
            );
        }
    }

    #[test]
    fn jpeg_png_tiff_roundtrip() {
        check_roundtrip(ImageFormat::Jpeg);
        check_roundtrip(ImageFormat::Png);
        check_roundtrip(ImageFormat::Tiff);
    }

    #[test]
    fn png_crc_is_valid() {
        let out = embed_xmp_png(&encode(ImageFormat::Png), &sample_packet(0)).unwrap();
        let len = u32::from_be_bytes([out[33], out[34], out[35], out[36]]) as usize;
        assert_eq!(&out[37..41], b"iTXt");
        let crc = u32::from_be_bytes(out[41 + len..45 + len].try_into().unwrap());
        assert_eq!(crc, crc32(&[&out[37..41 + len]]));
        // Known CRC-32 check value.
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
    }

    #[test]
    fn export_writer_embeds_source_metadata_and_honours_strip() {
        use crate::export::{ExportFormat, export_image_with_options};
        let dir = std::env::temp_dir().join(format!("rune_xmp_export_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.jpg");
        std::fs::write(&src, encode(ImageFormat::Jpeg)).unwrap();
        let mut meta = PhotoMeta::default();
        meta.iptc.title = "Exported".into();
        meta.iptc.add_keyword("A|B");
        meta.save_sidecar_in_place(&src).unwrap();

        let mut img = crate::generate_demo_hdr_scene(32, 24);
        img.source_path = Some(src.clone());
        let recipe = rune_editor_core::DevelopRecipe::default();
        for (name, fmt) in [
            ("o.jpg", ExportFormat::Jpeg { quality: 90 }),
            ("o.png", ExportFormat::Png8),
            ("o.tif", ExportFormat::Tiff16),
        ] {
            let dest = dir.join(name);
            let opts = ExportOptions {
                format: fmt,
                ..ExportOptions::default()
            };
            export_image_with_options(&img, &recipe, &dest, &opts).unwrap();
            let bytes = std::fs::read(&dest).unwrap();
            image::load_from_memory(&bytes).unwrap();
            let d = parse_xmp(&extract_xmp_bytes(&bytes).expect(name)).unwrap();
            assert_eq!(d.iptc.title, "Exported");
            assert_eq!(d.iptc.keywords, vec!["A|B"]);
            // The ICC profile embedded by `export_output::finish_encoded` must survive the
            // XMP injection that follows it.
            let icc = match name {
                "o.jpg" => crate::icc_embed::jpeg_extract_icc(&bytes),
                "o.png" => crate::icc_embed::png_extract_icc(&bytes),
                _ => crate::container::tiff_read_ifd0_tag(&bytes, 34675).unwrap(),
            };
            assert!(
                icc.is_some_and(|p| p.len() > 128 && &p[36..40] == b"acsp"),
                "{name}: ICC lost"
            );

            let stripped = dir.join(format!("s_{name}"));
            let opts = ExportOptions {
                format: fmt,
                strip_metadata: true,
                ..ExportOptions::default()
            };
            export_image_with_options(&img, &recipe, &stripped, &opts).unwrap();
            assert!(extract_xmp_bytes(&std::fs::read(&stripped).unwrap()).is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_inputs_are_rejected_without_panic() {
        assert_eq!(
            embed_xmp_bytes(b"RIFF....WEBP", sample_packet),
            Err(XmpEmbedError::UnsupportedContainer)
        );
        let jpg = encode(ImageFormat::Jpeg);
        for cut in [3usize, 5, 20, 100] {
            let _ = embed_xmp_bytes(&jpg[..cut.min(jpg.len())], sample_packet);
        }
        let png = encode(ImageFormat::Png);
        for cut in [9usize, 20, 40] {
            let _ = embed_xmp_bytes(&png[..cut], sample_packet);
        }
        let _ = embed_xmp_bytes(b"II*\0\xff\xff\xff\xff", sample_packet);
        let _ = embed_xmp_bytes(b"MM\0*\0\0\0\x08\0\0", sample_packet);
        assert!(extract_xmp_bytes(b"\xFF\xD8\xFF\xE1\x00").is_none());
        let huge = "x".repeat(70_000);
        assert_eq!(
            embed_xmp_jpeg(&jpg, &huge),
            Err(XmpEmbedError::PacketTooLarge)
        );
    }
}
