//! Generic post-encode container byte-injection helpers for exported raster files.
//!
//! The `image` crate encoders produce bare JPEG / PNG / TIFF / WebP streams. Color profiles
//! (ICC) and metadata packets (XMP / IPTC / EXIF) are injected afterwards by rewriting the
//! container structure in memory, without ever re-encoding pixel data:
//!
//! - **JPEG:** [`jpeg_insert_app_segment`] inserts an `APPn` marker segment after `SOI` and any
//!   leading `APPm` segments with `m <= n` (so `JFIF APP0` / `Exif APP1` stay first).
//! - **PNG:** [`png_insert_chunk`] inserts an ancillary chunk directly after `IHDR` (valid for
//!   `iCCP`, `iTXt`, `eXIf`, …), with [`png_remove_chunks`] to drop conflicting chunks.
//! - **TIFF:** [`tiff_set_ifd0_tag`] appends a new IFD0 (append-only, every existing offset stays
//!   valid) carrying one extra `UNDEFINED`/`BYTE` tag such as ICC `34675` or XMP `700`.
//! - **WebP:** [`webp_insert_chunk`] upgrades simple `VP8 `/`VP8L` files to the extended `VP8X`
//!   layout and inserts `ICCP` (before image data) or `EXIF`/`XMP ` (after image data) chunks.
//!
//! These helpers are deliberately format-generic so the ICC embedder (`icc_embed`) and metadata
//! embedders can share them.

use std::fmt;

/// Error returned when a container cannot be parsed or a payload does not fit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerError(pub String);

impl fmt::Display for ContainerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "container injection failed: {}", self.0)
    }
}

impl std::error::Error for ContainerError {}

/// `(chunk type / fourcc, payload byte range)` of one container chunk.
pub type ChunkSpan = ([u8; 4], std::ops::Range<usize>);

fn err<T>(msg: impl Into<String>) -> Result<T, ContainerError> {
    Err(ContainerError(msg.into()))
}

// ───────────────────────────── JPEG ─────────────────────────────

/// Maximum payload bytes of a single JPEG marker segment (`u16` length includes its own 2 bytes).
pub const JPEG_MAX_SEGMENT_PAYLOAD: usize = 65_533;

/// Inserts one `APPn` (`0xE0..=0xEF`) marker segment carrying `payload` into a baseline JPEG
/// stream, placing it after `SOI` and after any leading `APPm` segments with `m <= n`.
pub fn jpeg_insert_app_segment(
    jpeg: &[u8],
    marker: u8,
    payload: &[u8],
) -> Result<Vec<u8>, ContainerError> {
    jpeg_insert_app_segments(jpeg, marker, &[payload])
}

/// Multi-segment variant of [`jpeg_insert_app_segment`] (segments stay contiguous and ordered).
pub fn jpeg_insert_app_segments(
    jpeg: &[u8],
    marker: u8,
    payloads: &[&[u8]],
) -> Result<Vec<u8>, ContainerError> {
    if !(0xE0..=0xEF).contains(&marker) {
        return err(format!("marker 0x{marker:02X} is not an APPn marker"));
    }
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return err("not a JPEG stream (missing SOI)");
    }
    for p in payloads {
        if p.len() > JPEG_MAX_SEGMENT_PAYLOAD {
            return err(format!(
                "APP segment payload of {} bytes exceeds {JPEG_MAX_SEGMENT_PAYLOAD}",
                p.len()
            ));
        }
    }

    let mut pos = 2usize;
    while pos + 4 <= jpeg.len() && jpeg[pos] == 0xFF {
        let m = jpeg[pos + 1];
        if !(0xE0..=0xEF).contains(&m) || m > marker {
            break;
        }
        let len = u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > jpeg.len() {
            return err("truncated JPEG APP segment");
        }
        pos += 2 + len;
    }

    let extra: usize = payloads.iter().map(|p| p.len() + 4).sum();
    let mut out = Vec::with_capacity(jpeg.len() + extra);
    out.extend_from_slice(&jpeg[..pos]);
    for p in payloads {
        out.push(0xFF);
        out.push(marker);
        out.extend_from_slice(&((p.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(p);
    }
    out.extend_from_slice(&jpeg[pos..]);
    Ok(out)
}

/// Lists `(marker, payload)` for every marker segment preceding `SOS` (test/inspection helper).
pub fn jpeg_list_segments(jpeg: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, ContainerError> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return err("not a JPEG stream (missing SOI)");
    }
    let mut out = Vec::new();
    let mut pos = 2usize;
    while pos + 4 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            return err("JPEG marker sync lost");
        }
        let m = jpeg[pos + 1];
        let len = u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > jpeg.len() {
            return err("truncated JPEG segment");
        }
        out.push((m, jpeg[pos + 4..pos + 2 + len].to_vec()));
        if m == 0xDA {
            break;
        }
        pos += 2 + len;
    }
    Ok(out)
}

// ───────────────────────────── PNG ─────────────────────────────

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn crc32_table() -> &'static [u32; 256] {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, slot) in t.iter_mut().enumerate() {
            let mut c = n as u32;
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
    })
}

/// Standard CRC-32 (ISO-HDLC / PNG / zlib polynomial `0xEDB88320`).
pub fn crc32(parts: &[&[u8]]) -> u32 {
    let table = crc32_table();
    let mut c = 0xFFFF_FFFFu32;
    for part in parts {
        for &b in *part {
            c = table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        }
    }
    c ^ 0xFFFF_FFFF
}

/// Wraps `data` in a valid zlib stream using uncompressed (stored) deflate blocks.
///
/// ICC and XMP payloads are small, so stored blocks keep this dependency-free while remaining
/// fully RFC 1950/1951 compliant for every PNG decoder.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 65_535 * 5 + 11);
    out.extend_from_slice(&[0x78, 0x01]);
    let mut chunks = data.chunks(65_535).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    }
    while let Some(chunk) = chunks.next() {
        let last = chunks.peek().is_none();
        out.push(u8::from(last));
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// Decodes a zlib stream that uses only stored deflate blocks (inverse of [`zlib_stored`]).
pub fn zlib_stored_decode(stream: &[u8]) -> Option<Vec<u8>> {
    if stream.len() < 6 || stream[0] & 0x0F != 8 {
        return None;
    }
    let mut pos = 2usize;
    let mut out = Vec::new();
    loop {
        let hdr = *stream.get(pos)?;
        if (hdr >> 1) & 0x03 != 0 {
            return None;
        }
        let len = u16::from_le_bytes([*stream.get(pos + 1)?, *stream.get(pos + 2)?]) as usize;
        pos += 5;
        out.extend_from_slice(stream.get(pos..pos + len)?);
        pos += len;
        if hdr & 1 == 1 {
            break;
        }
    }
    Some(out)
}

/// Iterates `(chunk_type, data_range)` over every chunk of a PNG stream.
pub fn png_list_chunks(png: &[u8]) -> Result<Vec<ChunkSpan>, ContainerError> {
    if png.len() < 8 || png[..8] != PNG_SIGNATURE {
        return err("not a PNG stream (bad signature)");
    }
    let mut pos = 8usize;
    let mut out = Vec::new();
    while pos + 12 <= png.len() {
        let len = u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
        let ty = [png[pos + 4], png[pos + 5], png[pos + 6], png[pos + 7]];
        let data_start = pos + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            return err("PNG chunk length overflow");
        };
        if data_end + 4 > png.len() {
            return err("truncated PNG chunk");
        }
        out.push((ty, data_start..data_end));
        pos = data_end + 4;
        if &ty == b"IEND" {
            break;
        }
    }
    Ok(out)
}

/// Inserts an ancillary chunk directly after `IHDR` (before `PLTE` / `IDAT`).
pub fn png_insert_chunk(
    png: &[u8],
    chunk_type: [u8; 4],
    data: &[u8],
) -> Result<Vec<u8>, ContainerError> {
    let chunks = png_list_chunks(png)?;
    let Some((first_ty, first_range)) = chunks.first() else {
        return err("PNG has no chunks");
    };
    if first_ty != b"IHDR" {
        return err("PNG does not start with IHDR");
    }
    if data.len() > 0x7FFF_FFFF {
        return err("PNG chunk too large");
    }
    let insert_at = first_range.end + 4;
    let mut out = Vec::with_capacity(png.len() + data.len() + 12);
    out.extend_from_slice(&png[..insert_at]);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[&chunk_type, data]).to_be_bytes());
    out.extend_from_slice(&png[insert_at..]);
    Ok(out)
}

/// Removes every chunk whose type is listed in `types` (e.g. a conflicting `sRGB` before `iCCP`).
pub fn png_remove_chunks(png: &[u8], types: &[[u8; 4]]) -> Result<Vec<u8>, ContainerError> {
    let chunks = png_list_chunks(png)?;
    let mut out = Vec::with_capacity(png.len());
    out.extend_from_slice(&PNG_SIGNATURE);
    for (ty, range) in chunks {
        if types.contains(&ty) {
            continue;
        }
        out.extend_from_slice(&png[range.start - 8..range.end + 4]);
    }
    Ok(out)
}

// ───────────────────────────── TIFF ─────────────────────────────

#[derive(Clone, Copy)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn u16(self, b: &[u8]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes([b[0], b[1]]),
            Self::Big => u16::from_be_bytes([b[0], b[1]]),
        }
    }
    fn u32(self, b: &[u8]) -> u32 {
        match self {
            Self::Little => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Self::Big => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        }
    }
    fn put_u16(self, v: u16) -> [u8; 2] {
        match self {
            Self::Little => v.to_le_bytes(),
            Self::Big => v.to_be_bytes(),
        }
    }
    fn put_u32(self, v: u32) -> [u8; 4] {
        match self {
            Self::Little => v.to_le_bytes(),
            Self::Big => v.to_be_bytes(),
        }
    }
}

/// TIFF field type `BYTE` (used by XMP tag `700`).
pub const TIFF_TYPE_BYTE: u16 = 1;
/// TIFF field type `UNDEFINED` (used by ICC tag `34675`, IPTC `33723`).
pub const TIFF_TYPE_UNDEFINED: u16 = 7;

fn tiff_header(tiff: &[u8]) -> Result<(Endian, usize), ContainerError> {
    if tiff.len() < 8 {
        return err("TIFF too short");
    }
    let e = match &tiff[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return err("not a TIFF stream (bad byte order)"),
    };
    match e.u16(&tiff[2..4]) {
        42 => {}
        43 => return err("BigTIFF is not supported"),
        _ => return err("not a TIFF stream (bad magic)"),
    }
    Ok((e, e.u32(&tiff[4..8]) as usize))
}

/// Sets (adds or replaces) one IFD0 tag holding a raw byte payload, using an append-only
/// rewrite: the payload and a rebuilt IFD0 are appended and the header is repointed, so every
/// existing strip/tile/value offset remains valid.
pub fn tiff_set_ifd0_tag(
    tiff: &[u8],
    tag: u16,
    field_type: u16,
    data: &[u8],
) -> Result<Vec<u8>, ContainerError> {
    if field_type != TIFF_TYPE_BYTE && field_type != TIFF_TYPE_UNDEFINED {
        return err("only BYTE/UNDEFINED payload tags are supported");
    }
    let (e, ifd_off) = tiff_header(tiff)?;
    if ifd_off < 8 || ifd_off + 2 > tiff.len() {
        return err("IFD0 offset out of bounds");
    }
    let n = e.u16(&tiff[ifd_off..ifd_off + 2]) as usize;
    let entries_end = ifd_off + 2 + n * 12;
    if entries_end + 4 > tiff.len() {
        return err("truncated IFD0");
    }
    let next_ifd = e.u32(&tiff[entries_end..entries_end + 4]);

    let mut entries: Vec<[u8; 12]> = (0..n)
        .map(|i| {
            let s = ifd_off + 2 + i * 12;
            let mut entry = [0u8; 12];
            entry.copy_from_slice(&tiff[s..s + 12]);
            entry
        })
        .filter(|entry| e.u16(&entry[..2]) != tag)
        .collect();

    let mut out = tiff.to_vec();
    if !out.len().is_multiple_of(2) {
        out.push(0);
    }
    let mut new_entry = [0u8; 12];
    new_entry[..2].copy_from_slice(&e.put_u16(tag));
    new_entry[2..4].copy_from_slice(&e.put_u16(field_type));
    new_entry[4..8].copy_from_slice(&e.put_u32(data.len() as u32));
    if data.len() <= 4 {
        new_entry[8..8 + data.len()].copy_from_slice(data);
    } else {
        new_entry[8..12].copy_from_slice(&e.put_u32(out.len() as u32));
        out.extend_from_slice(data);
        if !out.len().is_multiple_of(2) {
            out.push(0);
        }
    }
    entries.push(new_entry);
    entries.sort_by_key(|entry| e.u16(&entry[..2]));

    let new_ifd_off = out.len();
    out.extend_from_slice(&e.put_u16(entries.len() as u16));
    for entry in &entries {
        out.extend_from_slice(entry);
    }
    out.extend_from_slice(&e.put_u32(next_ifd));
    if out.len() > u32::MAX as usize {
        return err("TIFF exceeds 4 GiB classic TIFF limit");
    }
    out[4..8].copy_from_slice(&e.put_u32(new_ifd_off as u32));
    Ok(out)
}

/// Reads the raw payload of an IFD0 tag (test/inspection helper).
pub fn tiff_read_ifd0_tag(tiff: &[u8], tag: u16) -> Result<Option<Vec<u8>>, ContainerError> {
    let (e, ifd_off) = tiff_header(tiff)?;
    if ifd_off + 2 > tiff.len() {
        return err("IFD0 offset out of bounds");
    }
    let n = e.u16(&tiff[ifd_off..ifd_off + 2]) as usize;
    for i in 0..n {
        let s = ifd_off + 2 + i * 12;
        if s + 12 > tiff.len() {
            return err("truncated IFD0");
        }
        if e.u16(&tiff[s..s + 2]) != tag {
            continue;
        }
        let ty = e.u16(&tiff[s + 2..s + 4]);
        if ty != TIFF_TYPE_BYTE && ty != TIFF_TYPE_UNDEFINED {
            return err("tag is not a byte payload");
        }
        let count = e.u32(&tiff[s + 4..s + 8]) as usize;
        if count <= 4 {
            return Ok(Some(tiff[s + 8..s + 8 + count].to_vec()));
        }
        let off = e.u32(&tiff[s + 8..s + 12]) as usize;
        return match tiff.get(off..off + count) {
            Some(b) => Ok(Some(b.to_vec())),
            None => err("tag payload out of bounds"),
        };
    }
    Ok(None)
}

// ───────────────────────────── WebP ─────────────────────────────

/// Where [`webp_insert_chunk`] places a new chunk relative to the image bitstream chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebpPlacement {
    /// Directly after `VP8X` (required for `ICCP`).
    BeforeImage,
    /// At the end of the file (required for `EXIF` / `XMP `).
    End,
}

/// `VP8X` feature flag for an embedded ICC profile.
pub const WEBP_FLAG_ICC: u8 = 0x20;
/// `VP8X` feature flag for EXIF metadata.
pub const WEBP_FLAG_EXIF: u8 = 0x08;
/// `VP8X` feature flag for XMP metadata.
pub const WEBP_FLAG_XMP: u8 = 0x04;
const WEBP_FLAG_ALPHA: u8 = 0x10;

fn webp_chunks(webp: &[u8]) -> Result<Vec<ChunkSpan>, ContainerError> {
    if webp.len() < 20 || &webp[..4] != b"RIFF" || &webp[8..12] != b"WEBP" {
        return err("not a WebP stream");
    }
    let mut pos = 12usize;
    let mut out = Vec::new();
    while pos + 8 <= webp.len() {
        let ty = [webp[pos], webp[pos + 1], webp[pos + 2], webp[pos + 3]];
        let len = u32::from_le_bytes([webp[pos + 4], webp[pos + 5], webp[pos + 6], webp[pos + 7]])
            as usize;
        let start = pos + 8;
        let end = start.checked_add(len).filter(|&e| e <= webp.len());
        let Some(end) = end else {
            return err("truncated WebP chunk");
        };
        out.push((ty, start..end));
        pos = end + (len & 1);
    }
    Ok(out)
}

fn push_riff_chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(ty);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if !data.len().is_multiple_of(2) {
        out.push(0);
    }
}

fn webp_canvas_from_bitstream(
    ty: &[u8; 4],
    data: &[u8],
) -> Result<(u32, u32, bool), ContainerError> {
    match ty {
        b"VP8L" => {
            if data.len() < 5 || data[0] != 0x2F {
                return err("bad VP8L header");
            }
            let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            let alpha = (bits >> 28) & 1 == 1;
            Ok((w, h, alpha))
        }
        b"VP8 " => {
            if data.len() < 10 || data[3..6] != [0x9D, 0x01, 0x2A] {
                return err("bad VP8 header");
            }
            let w = u16::from_le_bytes([data[6], data[7]]) as u32 & 0x3FFF;
            let h = u16::from_le_bytes([data[8], data[9]]) as u32 & 0x3FFF;
            Ok((w, h, false))
        }
        _ => err("unsupported WebP bitstream chunk"),
    }
}

/// Inserts a RIFF chunk into a WebP file, converting a simple `VP8 `/`VP8L` file into the
/// extended `VP8X` layout and setting `flag` in the `VP8X` feature byte.
pub fn webp_insert_chunk(
    webp: &[u8],
    fourcc: [u8; 4],
    data: &[u8],
    flag: u8,
    placement: WebpPlacement,
) -> Result<Vec<u8>, ContainerError> {
    let chunks = webp_chunks(webp)?;
    let Some((first_ty, first_range)) = chunks.first().cloned() else {
        return err("WebP has no chunks");
    };
    let mut out = Vec::with_capacity(webp.len() + data.len() + 40);
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");

    let rest: &[ChunkSpan] = if &first_ty == b"VP8X" {
        let mut vp8x = webp[first_range.clone()].to_vec();
        if vp8x.len() < 10 {
            return err("bad VP8X chunk");
        }
        vp8x[0] |= flag;
        push_riff_chunk(&mut out, b"VP8X", &vp8x);
        &chunks[1..]
    } else {
        let (w, h, alpha) = webp_canvas_from_bitstream(&first_ty, &webp[first_range.clone()])?;
        let mut vp8x = [0u8; 10];
        vp8x[0] = flag | if alpha { WEBP_FLAG_ALPHA } else { 0 };
        vp8x[4..7].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
        vp8x[7..10].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
        push_riff_chunk(&mut out, b"VP8X", &vp8x);
        &chunks[..]
    };

    if placement == WebpPlacement::BeforeImage {
        push_riff_chunk(&mut out, &fourcc, data);
    }
    for (ty, range) in rest {
        if *ty == fourcc {
            continue;
        }
        push_riff_chunk(&mut out, ty, &webp[range.clone()]);
    }
    if placement == WebpPlacement::End {
        push_riff_chunk(&mut out, &fourcc, data);
    }
    let riff_len = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff_len.to_le_bytes());
    Ok(out)
}

/// Returns the payload of the first chunk named `fourcc` (test/inspection helper).
pub fn webp_find_chunk(webp: &[u8], fourcc: [u8; 4]) -> Result<Option<Vec<u8>>, ContainerError> {
    Ok(webp_chunks(webp)?
        .into_iter()
        .find(|(ty, _)| *ty == fourcc)
        .map(|(_, r)| webp[r].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_reference_vector() {
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
        assert_eq!(crc32(&[b"IEND"]), 0xAE42_6082);
    }

    #[test]
    fn zlib_stored_round_trips_and_spans_blocks() {
        for len in [0usize, 1, 1000, 65_535, 65_536, 140_000] {
            let data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            let z = zlib_stored(&data);
            assert_eq!(z[0], 0x78);
            assert_eq!(((z[0] as u16) << 8 | z[1] as u16) % 31, 0, "FCHECK");
            assert_eq!(zlib_stored_decode(&z).unwrap(), data);
        }
    }

    #[test]
    fn jpeg_segment_inserted_after_app0_but_before_dqt() {
        // SOI, APP0(JFIF, 4 payload bytes), DQT(2 payload bytes), SOS(1), EOI.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x06, b'J', b'F', b'I', b'F', 0xFF, 0xDB, 0x00, 0x04,
            0x01, 0x02, 0xFF, 0xDA, 0x00, 0x03, 0x00, 0xFF, 0xD9,
        ];
        let out = jpeg_insert_app_segment(&jpeg, 0xE2, b"hello").unwrap();
        let segs = jpeg_list_segments(&out).unwrap();
        let markers: Vec<u8> = segs.iter().map(|(m, _)| *m).collect();
        assert_eq!(markers, vec![0xE0, 0xE2, 0xDB, 0xDA]);
        assert_eq!(segs[1].1, b"hello");
        assert!(jpeg_insert_app_segment(&jpeg, 0xDB, b"x").is_err());
        assert!(jpeg_insert_app_segment(&[0u8; 8], 0xE2, b"x").is_err());
        let huge = vec![0u8; JPEG_MAX_SEGMENT_PAYLOAD + 1];
        assert!(jpeg_insert_app_segment(&jpeg, 0xE2, &huge).is_err());
    }

    #[test]
    fn tiff_set_tag_appends_ifd_and_preserves_entries() {
        // Minimal little-endian TIFF: header + IFD0 with one entry (ImageWidth=7).
        let mut t = Vec::new();
        t.extend_from_slice(b"II");
        t.extend_from_slice(&42u16.to_le_bytes());
        t.extend_from_slice(&8u32.to_le_bytes());
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&256u16.to_le_bytes());
        t.extend_from_slice(&3u16.to_le_bytes());
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(&7u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());

        let payload: Vec<u8> = (0..37u8).collect();
        let out = tiff_set_ifd0_tag(&t, 34675, TIFF_TYPE_UNDEFINED, &payload).unwrap();
        assert_eq!(tiff_read_ifd0_tag(&out, 34675).unwrap().unwrap(), payload);
        // Replacing keeps a single entry.
        let out2 = tiff_set_ifd0_tag(&out, 34675, TIFF_TYPE_UNDEFINED, b"ab").unwrap();
        assert_eq!(tiff_read_ifd0_tag(&out2, 34675).unwrap().unwrap(), b"ab");
        let ifd = u32::from_le_bytes(out2[4..8].try_into().unwrap()) as usize;
        assert_eq!(u16::from_le_bytes([out2[ifd], out2[ifd + 1]]), 2);
        // ImageWidth entry is preserved and stays sorted first.
        assert_eq!(u16::from_le_bytes([out2[ifd + 2], out2[ifd + 3]]), 256);
        assert!(tiff_set_ifd0_tag(b"XX", 1, TIFF_TYPE_UNDEFINED, b"").is_err());
    }
}
