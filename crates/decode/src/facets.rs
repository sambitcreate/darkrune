//! Builds `PhotoFacts` (EXIF camera/lens/ISO/date, oriented dimensions, rating / flag /
//! color tag / keywords / IPTC text) for faceted browsing and Smart Album evaluation.

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rune_editor_core::PhotoMeta;
use rune_editor_core::albums::{PhotoFacts, SmartAlbum, orientation_label};
use rune_editor_core::metadata::IPTC_FIELDS;

use crate::{extract_exif_from_path, probe_image_dimensions};

/// Normalizes an EXIF `YYYY:MM:DD HH:MM:SS` (or ISO 8601) timestamp to `YYYY-MM-DD`.
pub fn normalize_exif_date(raw: &str) -> Option<String> {
    let d: String = raw.trim().chars().take(10).collect();
    let d = d.replace(':', "-");
    let bytes = d.as_bytes();
    let ok = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && d.chars()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    (ok && !d.starts_with("0000")).then_some(d)
}

/// Builds facts for one photo from an already-loaded `PhotoMeta` (no sidecar re-read).
pub fn photo_facts_with_meta(path: &Path, meta: &PhotoMeta) -> PhotoFacts {
    let exif = extract_exif_from_path(path);
    let (camera, lens, iso, date) = match exif {
        Some(ex) => (
            ex.camera_model.filter(|s| !s.trim().is_empty()),
            ex.lens_model.filter(|s| !s.trim().is_empty()),
            ex.iso.filter(|&i| i > 0),
            ex.date_taken.as_deref().and_then(normalize_exif_date),
        ),
        None => (None, None, None, None),
    };
    let orientation = probe_image_dimensions(path)
        .ok()
        .map(|[w, h]| orientation_label(w, h).to_owned());
    let mut search_text = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    for f in IPTC_FIELDS {
        let v = f.get(&meta.iptc);
        if !v.is_empty() {
            search_text.push('\n');
            search_text.push_str(&v.to_lowercase());
        }
    }
    PhotoFacts {
        path: path.to_path_buf(),
        camera,
        lens,
        iso,
        date,
        orientation,
        rating: meta.rating.min(5),
        flag: meta.flag,
        color_tag: meta.color_tag,
        keywords: meta.iptc.keywords.clone(),
        search_text,
    }
}

/// Builds facts for one photo, loading its `.rune-edit.json` (or `.xmp`) metadata.
pub fn photo_facts(path: &Path) -> PhotoFacts {
    let meta = match PhotoMeta::load_sidecar(path) {
        Ok(Some(m)) => m,
        _ => rune_editor_core::xmp::load_xmp_sidecar(path)
            .ok()
            .flatten()
            .map(rune_editor_core::xmp::photo_meta_from_xmp)
            .unwrap_or_default(),
    };
    photo_facts_with_meta(path, &meta)
}

/// Builds facts for many photos in parallel (input order preserved).
pub fn photo_facts_many(paths: &[PathBuf]) -> Vec<PhotoFacts> {
    paths.par_iter().map(|p| photo_facts(p)).collect()
}

/// Returns the paths of `facts` matching `album`, in input order.
pub fn album_members(album: &SmartAlbum, facts: &[PhotoFacts]) -> Vec<PathBuf> {
    facts
        .iter()
        .filter(|f| album.matches(f))
        .map(|f| f.path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_date_normalization() {
        assert_eq!(
            normalize_exif_date("2026:11:27 10:11:12").as_deref(),
            Some("2026-11-27")
        );
        assert_eq!(
            normalize_exif_date("2026-11-27T10:11:12Z").as_deref(),
            Some("2026-11-27")
        );
        assert_eq!(normalize_exif_date("0000:00:00 00:00:00"), None);
        assert_eq!(normalize_exif_date("garbage"), None);
        assert_eq!(normalize_exif_date(""), None);
    }

    #[test]
    fn facts_include_sidecar_metadata_and_orientation() {
        let d = std::env::temp_dir().join(format!("rune_facets_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("tall.png");
        image::RgbImage::new(4, 8).save(&p).unwrap();
        let mut meta = PhotoMeta {
            rating: 4,
            ..PhotoMeta::default()
        };
        meta.iptc.title = "Paris Night".into();
        meta.iptc.add_keyword("Places|Paris");
        meta.save_sidecar_in_place(&p).unwrap();
        let f = photo_facts(&p);
        assert_eq!(f.orientation.as_deref(), Some("portrait"));
        assert_eq!(f.rating, 4);
        assert!(f.search_text.contains("paris night"));
        let album = SmartAlbum {
            name: "p".into(),
            match_mode: Default::default(),
            rules: vec![
                rune_editor_core::albums::parse_rule_expr("keyword=Paris").unwrap(),
                rune_editor_core::albums::parse_rule_expr("orientation=portrait").unwrap(),
            ],
        };
        assert_eq!(album_members(&album, &[f]), vec![p.clone()]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
