//! Standards-compliant XMP packet writer and bounded, escape-correct reader for descriptive
//! metadata (`dc:*`, `photoshop:*`, `xmpRights:*`, `lr:hierarchicalSubject`, `xmp:Rating`,
//! `xmp:Label`).
//!
//! Used for `<stem>.xmp` sidecar sync (opt-in) and for embedding packets into exported
//! JPEG / PNG / TIFF files (`darkrune_decode::xmp`). The reader is intentionally a small,
//! hand-rolled scanner rather than a general XML parser: it refuses DTDs / entity declarations
//! (XXE / billion-laughs), caps input size, and only extracts the properties Darkrune understands.

use std::path::{Path, PathBuf};

use crate::CoreError;
use crate::metadata::{IPTC_FIELDS, IptcMeta, XmpKind};
use crate::session::{ColorTag, CullFlag, PhotoMeta, atomic_write_bytes};

/// Hard cap on XMP input accepted by the reader (sidecars & embedded packets).
pub const MAX_XMP_BYTES: usize = 1024 * 1024;

/// Marker namespace identifying sidecars written by Darkrune (safe to overwrite).
pub const DARKRUNE_XMP_NS: &str = "https://darkrune.app/ns/xmp/1.0/";

const NS_DECLS: &[(&str, &str)] = &[
    ("dc", "http://purl.org/dc/elements/1.1/"),
    ("xmp", "http://ns.adobe.com/xap/1.0/"),
    ("photoshop", "http://ns.adobe.com/photoshop/1.0/"),
    (
        "Iptc4xmpCore",
        "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/",
    ),
    ("xmpRights", "http://ns.adobe.com/xap/1.0/rights/"),
    ("lr", "http://ns.adobe.com/lightroom/1.0/"),
    ("darkrune", DARKRUNE_XMP_NS),
];

/// Descriptive + culling metadata carried by an XMP packet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct XmpData {
    pub rating: u8,
    pub flag: CullFlag,
    pub color_tag: ColorTag,
    pub iptc: IptcMeta,
}

impl XmpData {
    pub fn from_meta(meta: &PhotoMeta) -> Self {
        Self {
            rating: meta.rating.min(5),
            flag: meta.flag,
            color_tag: meta.color_tag,
            iptc: meta.iptc.clone(),
        }
    }
}

/// Escapes text for XML element content and attribute values, dropping characters that are
/// illegal in XML 1.0 (C0 controls other than `\t`, `\n`, `\r`; U+FFFE/U+FFFF; lone surrogates
/// cannot occur in Rust `str`).
pub fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#xA;"),
            '\t' | '\r' => out.push(' '),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Decodes the five predefined XML entities plus decimal / hex character references.
/// Unknown or malformed entities are kept literally; invalid code points are dropped.
pub fn xml_unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(semi) = after.find(';').filter(|&i| i <= 12) else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = &after[..semi];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                if !(c.is_control() && c != '\n') {
                    out.push(c);
                } else if c == '\n' {
                    out.push('\n');
                }
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn label_for_tag(tag: ColorTag) -> Option<&'static str> {
    (tag != ColorTag::None).then(|| tag.label())
}

/// Serializes `data` as a complete XMP packet (`<?xpacket …?>` wrapped). `padding` adds
/// trailing whitespace (recommended `2048` for embedded packets so editors can update in place).
pub fn build_xmp_packet(data: &XmpData, padding: usize) -> String {
    let iptc = data.iptc.sanitized();
    let mut s = String::with_capacity(2048 + padding);
    s.push_str("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    s.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Darkrune\">\n");
    s.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    s.push_str("  <rdf:Description rdf:about=\"\"");
    for (prefix, uri) in NS_DECLS {
        s.push_str(&format!("\n    xmlns:{prefix}=\"{uri}\""));
    }
    s.push_str("\n    xmp:CreatorTool=\"Darkrune\"");
    let rating: i32 = if data.flag == CullFlag::Reject {
        -1
    } else {
        i32::from(data.rating.min(5))
    };
    s.push_str(&format!("\n    xmp:Rating=\"{rating}\""));
    if let Some(label) = label_for_tag(data.color_tag) {
        s.push_str(&format!("\n    xmp:Label=\"{}\"", xml_escape(label)));
    }
    if data.flag == CullFlag::Pick {
        s.push_str("\n    darkrune:Pick=\"True\"");
    }
    s.push_str(">\n");

    for f in IPTC_FIELDS {
        let v = f.get(&iptc);
        if v.is_empty() {
            continue;
        }
        let qn = format!("{}:{}", f.xmp_ns, f.xmp_name);
        let ev = xml_escape(v);
        match f.xmp_kind {
            XmpKind::Simple => s.push_str(&format!("   <{qn}>{ev}</{qn}>\n")),
            XmpKind::LangAlt => s.push_str(&format!(
                "   <{qn}>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{ev}</rdf:li>\n    </rdf:Alt>\n   </{qn}>\n"
            )),
            XmpKind::Seq => s.push_str(&format!(
                "   <{qn}>\n    <rdf:Seq>\n     <rdf:li>{ev}</rdf:li>\n    </rdf:Seq>\n   </{qn}>\n"
            )),
        }
    }
    if !iptc.keywords.is_empty() {
        s.push_str("   <dc:subject>\n    <rdf:Bag>\n");
        for k in iptc.flat_keywords() {
            s.push_str(&format!("     <rdf:li>{}</rdf:li>\n", xml_escape(&k)));
        }
        s.push_str("    </rdf:Bag>\n   </dc:subject>\n");
        s.push_str("   <lr:hierarchicalSubject>\n    <rdf:Bag>\n");
        for k in iptc.hierarchical_keywords_expanded() {
            s.push_str(&format!("     <rdf:li>{}</rdf:li>\n", xml_escape(&k)));
        }
        s.push_str("    </rdf:Bag>\n   </lr:hierarchicalSubject>\n");
    }
    s.push_str("  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n");
    if padding > 0 {
        let line = " ".repeat(99) + "\n";
        let mut left = padding;
        while left > 0 {
            let take = left.min(line.len());
            s.push_str(&line[line.len() - take..]);
            left -= take;
        }
    }
    s.push_str("<?xpacket end=\"w\"?>");
    s
}

/// Returns the raw inner text of the first `<qname …>…</qname>` element, if present.
fn element_inner<'a>(xml: &'a str, qname: &str) -> Option<&'a str> {
    let open = format!("<{qname}");
    let close = format!("</{qname}>");
    let mut search = 0;
    while let Some(rel) = xml[search..].find(&open) {
        let start = search + rel;
        let after = &xml[start + open.len()..];
        // Ensure exact tag name match (next char is whitespace, `>` or `/`).
        match after.chars().next() {
            Some(c) if c == '>' || c == '/' || c.is_whitespace() => {}
            _ => {
                search = start + open.len();
                continue;
            }
        }
        let gt = after.find('>')?;
        if after[..gt].ends_with('/') {
            return Some("");
        }
        let body_start = start + open.len() + gt + 1;
        let end_rel = xml[body_start..].find(&close)?;
        return Some(&xml[body_start..body_start + end_rel]);
    }
    None
}

/// Returns the value of attribute `qname="…"` appearing anywhere inside an `rdf:Description` tag.
fn attribute_value(xml: &str, qname: &str) -> Option<String> {
    let mut search = 0;
    while let Some(rel) = xml[search..].find(qname) {
        let start = search + rel;
        let prev_ok = start == 0
            || xml[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let after = xml[start + qname.len()..].trim_start();
        if prev_ok && let Some(rest) = after.strip_prefix('=') {
            let rest = rest.trim_start();
            let quote = rest.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &rest[1..];
                let end = body.find(quote)?;
                return Some(xml_unescape(&body[..end]));
            }
        }
        search = start + qname.len();
    }
    None
}

/// Collects the text of every `<rdf:li …>…</rdf:li>` inside `inner`.
fn rdf_items(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = inner;
    while let Some(pos) = rest.find("<rdf:li") {
        let after = &rest[pos + 7..];
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</rdf:li>") else {
            break;
        };
        out.push(xml_unescape(strip_tags(&body[..end]).trim()));
        rest = &body[end + 9..];
        if out.len() >= 4096 {
            break;
        }
    }
    out
}

fn strip_tags(s: &str) -> &str {
    // Nested markup inside `rdf:li` is not expected for these properties; ignore if present.
    if s.contains('<') { "" } else { s }
}

/// Reads a single property value: simple element, attribute, or first `rdf:li` of an array.
fn property_text(xml: &str, qname: &str) -> Option<String> {
    if let Some(inner) = element_inner(xml, qname) {
        if inner.contains("<rdf:") {
            // Prefer x-default for LangAlt; otherwise first item.
            if let Some(pos) = inner.find("xml:lang=\"x-default\"") {
                let sub = &inner[pos..];
                if let (Some(gt), Some(end)) = (sub.find('>'), sub.find("</rdf:li>"))
                    && gt < end
                {
                    return Some(xml_unescape(sub[gt + 1..end].trim()));
                }
            }
            return rdf_items(inner).into_iter().next();
        }
        return Some(xml_unescape(strip_tags(inner).trim()));
    }
    attribute_value(xml, qname)
}

/// Parses descriptive + culling metadata from an XMP packet (or `.xmp` sidecar document).
///
/// Rejects inputs larger than [`MAX_XMP_BYTES`] and any document containing a DTD or entity
/// declaration. All extracted text is re-sanitized through [`IptcMeta::sanitized`].
pub fn parse_xmp(xml: &str) -> Result<XmpData, CoreError> {
    if xml.len() > MAX_XMP_BYTES {
        return Err(CoreError::Validation(format!(
            "XMP packet too large ({} bytes > {MAX_XMP_BYTES})",
            xml.len()
        )));
    }
    if xml.contains("<!DOCTYPE") || xml.contains("<!ENTITY") {
        return Err(CoreError::Validation(
            "XMP packets with DTD / entity declarations are not accepted".to_owned(),
        ));
    }
    if !xml.contains("rdf:RDF") && !xml.contains("x:xmpmeta") {
        return Err(CoreError::Validation(
            "Not an XMP packet (missing rdf:RDF)".to_owned(),
        ));
    }
    let mut data = XmpData::default();
    if let Some(r) = property_text(xml, "xmp:Rating") {
        match r.trim().parse::<f32>() {
            Ok(v) if v < 0.0 => data.flag = CullFlag::Reject,
            Ok(v) if v.is_finite() => data.rating = v.round().clamp(0.0, 5.0) as u8,
            _ => {}
        }
    }
    if let Some(label) = property_text(xml, "xmp:Label") {
        data.color_tag = ColorTag::from_cli_str(&label).unwrap_or_default();
    }
    if data.flag == CullFlag::None
        && property_text(xml, "darkrune:Pick").is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        data.flag = CullFlag::Pick;
    }
    let mut iptc = IptcMeta::default();
    for f in IPTC_FIELDS {
        if let Some(v) = property_text(xml, &format!("{}:{}", f.xmp_ns, f.xmp_name)) {
            *f.get_mut(&mut iptc) = v;
        }
    }
    // Prefer hierarchical keywords; fall back to flat dc:subject.
    let hier = element_inner(xml, "lr:hierarchicalSubject")
        .map(rdf_items)
        .unwrap_or_default();
    let flat = element_inner(xml, "dc:subject")
        .map(rdf_items)
        .unwrap_or_default();
    // Keep only leaf paths from an ancestor-expanded hierarchical list.
    let lower: Vec<String> = hier.iter().map(|h| h.to_lowercase()).collect();
    for (i, h) in hier.iter().enumerate() {
        let prefix = format!("{}|", lower[i]);
        if !lower.iter().any(|o| o.starts_with(&prefix)) {
            iptc.keywords.push(h.clone());
        }
    }
    for k in flat {
        let kl = k.to_lowercase();
        let covered = lower
            .iter()
            .any(|h| h.split('|').any(|seg| seg == kl.as_str()));
        if !covered {
            iptc.keywords.push(k);
        }
    }
    data.iptc = iptc.sanitized();
    Ok(data)
}

/// `<stem>.xmp` sidecar path next to `photo` (Lightroom / Capture One convention).
pub fn xmp_sidecar_path_for(photo: &Path) -> PathBuf {
    photo.with_extension("xmp")
}

/// Loads `<stem>.xmp` next to `photo` if it exists (bounded read).
pub fn load_xmp_sidecar(photo: &Path) -> Result<Option<XmpData>, CoreError> {
    let path = xmp_sidecar_path_for(photo);
    let Ok(md) = std::fs::symlink_metadata(&path) else {
        return Ok(None);
    };
    if !md.file_type().is_file() {
        return Ok(None);
    }
    if md.len() as usize > MAX_XMP_BYTES {
        return Err(CoreError::Validation(format!(
            "XMP sidecar '{}' exceeds {MAX_XMP_BYTES} bytes",
            path.display()
        )));
    }
    let bytes = std::fs::read(&path)?;
    let text = String::from_utf8_lossy(&bytes);
    parse_xmp(&text).map(Some)
}

/// Builds a `PhotoMeta` seeded from an XMP sidecar (used on folder scan when no
/// `.darkrune-edit.json` exists yet).
pub fn photo_meta_from_xmp(data: XmpData) -> PhotoMeta {
    PhotoMeta {
        rating: data.rating,
        flag: data.flag,
        color_tag: data.color_tag,
        iptc: data.iptc,
        ..PhotoMeta::default()
    }
}

/// Atomically writes `<stem>.xmp` next to `photo` from `meta`.
///
/// Never touches the photo itself. Refuses to replace a foreign (non-Darkrune) `.xmp` sidecar —
/// which may carry another application's develop settings — unless `overwrite_foreign` is set.
pub fn write_xmp_sidecar(
    photo: &Path,
    meta: &PhotoMeta,
    overwrite_foreign: bool,
) -> Result<PathBuf, CoreError> {
    let path = xmp_sidecar_path_for(photo);
    if path == photo {
        return Err(CoreError::Validation(
            "Refusing to write XMP sidecar over the source photo".to_owned(),
        ));
    }
    if let Ok(md) = std::fs::symlink_metadata(&path) {
        if !md.file_type().is_file() {
            return Err(CoreError::Validation(format!(
                "Refusing to write XMP sidecar through non-regular file '{}'",
                path.display()
            )));
        }
        if !overwrite_foreign {
            // Bounded read: only the first `MAX_XMP_BYTES` matter for the ownership check, so a
            // huge foreign `.xmp` is never pulled fully into memory.
            let mut existing = Vec::new();
            {
                use std::io::Read as _;
                std::fs::File::open(&path)?
                    .take(MAX_XMP_BYTES as u64)
                    .read_to_end(&mut existing)?;
            }
            let text = String::from_utf8_lossy(&existing);
            if !text.contains(DARKRUNE_XMP_NS) {
                return Err(CoreError::Validation(format!(
                    "Existing XMP sidecar '{}' was written by another application; refusing to overwrite (pass --xmp-overwrite / overwrite_foreign: true)",
                    path.display()
                )));
            }
        }
    }
    let packet = build_xmp_packet(&XmpData::from_meta(meta), 0);
    atomic_write_bytes(&path, packet.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> XmpData {
        let mut iptc = IptcMeta {
            title: "Sunset <over> \"Paris\" & 'Rome'".into(),
            caption: "Line 1\nLine 2 — ünïcödé 📷".into(),
            creator: "Ada Lovelace".into(),
            copyright: "© 2026 Ada".into(),
            city: "Paris".into(),
            country: "France".into(),
            job_id: "JOB-42".into(),
            usage_terms: "Editorial only".into(),
            ..IptcMeta::default()
        };
        iptc.add_keyword("Places|Europe|Paris");
        iptc.add_keyword("Golden Hour");
        XmpData {
            rating: 4,
            flag: CullFlag::Pick,
            color_tag: ColorTag::Red,
            iptc,
        }
    }

    #[test]
    fn roundtrip_preserves_all_fields() {
        let d = sample();
        let pkt = build_xmp_packet(&d, 512);
        assert!(pkt.starts_with("<?xpacket begin="));
        assert!(pkt.ends_with("<?xpacket end=\"w\"?>"));
        assert!(pkt.contains("<lr:hierarchicalSubject>"));
        assert!(pkt.contains("xmp:Label=\"Red\""));
        assert!(pkt.contains("&lt;over&gt; &quot;Paris&quot; &amp; &apos;Rome&apos;"));
        let back = parse_xmp(&pkt).unwrap();
        assert_eq!(
            back,
            XmpData {
                iptc: d.iptc.sanitized(),
                ..d
            }
        );
    }

    #[test]
    fn reject_maps_to_negative_rating() {
        let d = XmpData {
            flag: CullFlag::Reject,
            ..XmpData::default()
        };
        let pkt = build_xmp_packet(&d, 0);
        assert!(pkt.contains("xmp:Rating=\"-1\""));
        assert_eq!(parse_xmp(&pkt).unwrap().flag, CullFlag::Reject);
    }

    #[test]
    fn parses_foreign_lightroom_style_packet() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmp:Rating='3' xmp:Label="Green" photoshop:City="K&#246;ln">
<dc:subject><rdf:Bag><rdf:li>Animals</rdf:li><rdf:li>Dog</rdf:li><rdf:li>Pets</rdf:li></rdf:Bag></dc:subject>
<lr:hierarchicalSubject><rdf:Bag><rdf:li>Animals</rdf:li><rdf:li>Animals|Dog</rdf:li></rdf:Bag></lr:hierarchicalSubject>
<dc:creator><rdf:Seq><rdf:li>Bob &amp; Co</rdf:li></rdf:Seq></dc:creator>
<dc:title><rdf:Alt><rdf:li xml:lang="de">Hund</rdf:li><rdf:li xml:lang="x-default">Dog</rdf:li></rdf:Alt></dc:title>
</rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let d = parse_xmp(xml).unwrap();
        assert_eq!(d.rating, 3);
        assert_eq!(d.color_tag, ColorTag::Green);
        assert_eq!(d.iptc.city, "Köln");
        assert_eq!(d.iptc.creator, "Bob & Co");
        assert_eq!(d.iptc.title, "Dog");
        assert_eq!(d.iptc.keywords, vec!["Animals|Dog", "Pets"]);
    }

    #[test]
    fn rejects_malicious_inputs() {
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaa">]><x:xmpmeta><rdf:RDF/></x:xmpmeta>"#;
        assert!(parse_xmp(xxe).is_err());
        let huge = format!("<rdf:RDF>{}</rdf:RDF>", "a".repeat(MAX_XMP_BYTES + 1));
        assert!(parse_xmp(&huge).is_err());
        assert!(parse_xmp("plain text").is_err());
        // Truncated / unbalanced markup must not panic.
        for s in [
            "<rdf:RDF><dc:title><rdf:Alt><rdf:li",
            "<rdf:RDF xmp:Rating=\"",
            "<rdf:RDF><dc:subject><rdf:Bag><rdf:li>x",
            "<rdf:RDF>&#xFFFFFFFF; &#0; &bogus; &#x41;",
            "<rdf:RDF xmp:Rating=\"NaN\" xmp:Rating2=\"9\">",
            "<rdf:RDF xmp:Rating=\"99\"/>",
        ] {
            let _ = parse_xmp(s);
        }
        assert_eq!(parse_xmp("<rdf:RDF xmp:Rating=\"99\"/>").unwrap().rating, 5);
    }

    #[test]
    fn escape_fuzz_roundtrip() {
        // Deterministic pseudo-random strings over a hostile alphabet.
        let alphabet: Vec<char> = "<>&\"' \n\t\u{0}\u{1}\u{7f}aZ9é📷;#x]]>-->"
            .chars()
            .collect();
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..500 {
            let mut s = String::new();
            for _ in 0..24 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                s.push(alphabet[(seed % alphabet.len() as u64) as usize]);
            }
            let esc = xml_escape(&s);
            assert!(!esc.contains('<') && !esc.contains('>') && !esc.contains('"'));
            let d = XmpData {
                iptc: IptcMeta {
                    caption: s.clone(),
                    title: s.clone(),
                    ..IptcMeta::default()
                },
                ..XmpData::default()
            };
            let back = parse_xmp(&build_xmp_packet(&d, 0)).unwrap();
            assert_eq!(back.iptc, d.iptc.sanitized(), "input {s:?}");
        }
    }

    #[test]
    fn sidecar_write_refuses_foreign_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("rune_xmp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("IMG_1.CR3");
        std::fs::write(&photo, b"raw").unwrap();
        let mut meta = PhotoMeta::default();
        meta.iptc.title = "Hello".into();
        meta.rating = 2;
        let p = write_xmp_sidecar(&photo, &meta, false).unwrap();
        assert_eq!(p, dir.join("IMG_1.xmp"));
        // Rewriting our own sidecar is allowed.
        write_xmp_sidecar(&photo, &meta, false).unwrap();
        let loaded = load_xmp_sidecar(&photo).unwrap().unwrap();
        assert_eq!(loaded.iptc.title, "Hello");
        assert_eq!(loaded.rating, 2);
        // Foreign sidecar is protected.
        std::fs::write(&p, "<x:xmpmeta><rdf:RDF></rdf:RDF></x:xmpmeta>").unwrap();
        assert!(write_xmp_sidecar(&photo, &meta, false).is_err());
        write_xmp_sidecar(&photo, &meta, true).unwrap();
        assert_eq!(std::fs::read(&photo).unwrap(), b"raw");
        // Folder scan imports the XMP when no `.darkrune-edit.json` exists, and IPTC is searchable.
        let mut cat = crate::session::SessionCatalog::from_paths(None, vec![photo.clone()]);
        assert_eq!(cat.entries[0].meta.iptc.title, "Hello");
        assert_eq!(cat.entries[0].meta.rating, 2);
        cat.set_search_query("hello");
        assert_eq!(cat.filtered_indices(), vec![0]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
