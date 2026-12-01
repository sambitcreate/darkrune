//! Faceted browsing counts and persisted **Smart Albums** (named boolean filter rules).
//!
//! `PhotoFacts` is a UI-agnostic per-photo summary (EXIF + sidecar metadata) built by
//! `darkrune_decode::facets`. Smart Albums are stored in `<session folder>/.darkrune-session.json`
//! with atomic writes and hard caps on album / rule counts and string sizes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::CoreError;
use crate::metadata::sanitize_meta_text;
use crate::session::{ColorTag, CullFlag, atomic_write_bytes};

/// Session-level settings file holding Smart Albums.
pub const SESSION_FILE_NAME: &str = ".darkrune-session.json";
pub const MAX_ALBUMS: usize = 128;
pub const MAX_RULES_PER_ALBUM: usize = 32;
pub const MAX_ALBUM_NAME_LEN: usize = 64;
const MAX_RULE_VALUE_LEN: usize = 256;
const MAX_SESSION_FILE_BYTES: u64 = 1024 * 1024;

/// Per-photo facts used for facet counts and Smart Album matching.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoFacts {
    pub path: PathBuf,
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    /// `YYYY-MM-DD` capture date when known.
    pub date: Option<String>,
    /// `landscape`, `portrait`, or `square`.
    pub orientation: Option<String>,
    pub rating: u8,
    pub flag: CullFlag,
    pub color_tag: ColorTag,
    /// Hierarchical keywords (`A|B|C`).
    pub keywords: Vec<String>,
    /// Lower-cased searchable text (filename + IPTC fields).
    #[serde(skip)]
    pub search_text: String,
}

/// ISO facet bucket label.
pub fn iso_bucket(iso: u32) -> &'static str {
    match iso {
        0..=200 => "≤200",
        201..=800 => "201–800",
        801..=3200 => "801–3200",
        3201..=12800 => "3201–12800",
        _ => ">12800",
    }
}

/// Orientation label from oriented pixel dimensions.
pub fn orientation_label(width: u32, height: u32) -> &'static str {
    use std::cmp::Ordering;
    match width.cmp(&height) {
        Ordering::Greater => "landscape",
        Ordering::Less => "portrait",
        Ordering::Equal => "square",
    }
}

/// Facet counts across a set of photos (value → photo count).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Facets {
    pub total: usize,
    pub camera: BTreeMap<String, usize>,
    pub lens: BTreeMap<String, usize>,
    pub iso: BTreeMap<String, usize>,
    /// Capture month `YYYY-MM`.
    pub date: BTreeMap<String, usize>,
    pub orientation: BTreeMap<String, usize>,
    pub rating: BTreeMap<String, usize>,
    pub flag: BTreeMap<String, usize>,
    pub color_tag: BTreeMap<String, usize>,
    /// Ancestor-expanded keyword paths.
    pub keyword: BTreeMap<String, usize>,
}

fn bump(map: &mut BTreeMap<String, usize>, key: impl Into<String>) {
    *map.entry(key.into()).or_default() += 1;
}

/// Computes faceted counts (unknown EXIF values are counted under `unknown`).
pub fn compute_facets(photos: &[PhotoFacts]) -> Facets {
    let mut f = Facets {
        total: photos.len(),
        ..Facets::default()
    };
    for p in photos {
        bump(
            &mut f.camera,
            p.camera.clone().unwrap_or_else(|| "unknown".into()),
        );
        bump(
            &mut f.lens,
            p.lens.clone().unwrap_or_else(|| "unknown".into()),
        );
        bump(&mut f.iso, p.iso.map_or("unknown", iso_bucket));
        bump(
            &mut f.date,
            p.date
                .as_deref()
                .map_or_else(|| "unknown".to_owned(), |d| d.chars().take(7).collect()),
        );
        bump(
            &mut f.orientation,
            p.orientation.clone().unwrap_or_else(|| "unknown".into()),
        );
        bump(&mut f.rating, p.rating.min(5).to_string());
        bump(
            &mut f.flag,
            match p.flag {
                CullFlag::None => "none",
                CullFlag::Pick => "pick",
                CullFlag::Reject => "reject",
            },
        );
        bump(&mut f.color_tag, p.color_tag.cli_slug());
        let mut seen: Vec<String> = Vec::new();
        for k in &p.keywords {
            for a in crate::metadata::keyword_ancestors(k) {
                if !seen.iter().any(|s| s.eq_ignore_ascii_case(&a)) {
                    seen.push(a);
                }
            }
        }
        for k in seen {
            bump(&mut f.keyword, k);
        }
    }
    f
}

/// One Smart Album rule (`{"field": "min_rating", "value": 3}`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "field",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum AlbumRule {
    MinRating(u8),
    Rating(u8),
    Flag(CullFlag),
    ColorTag(ColorTag),
    /// Keyword path, hierarchy prefix, or leaf name (case-insensitive).
    Keyword(String),
    /// Case-insensitive substring of camera model.
    Camera(String),
    /// Case-insensitive substring of lens model.
    Lens(String),
    IsoAtLeast(u32),
    IsoAtMost(u32),
    /// Capture date prefix (`2026`, `2026-11`, `2026-11-27`).
    Date(String),
    /// `landscape`, `portrait`, or `square`.
    Orientation(String),
    /// Case-insensitive substring of filename or any IPTC text field.
    Text(String),
}

impl AlbumRule {
    fn sanitized(&self) -> Self {
        let t = |s: &String| sanitize_meta_text(s, MAX_RULE_VALUE_LEN, false);
        match self {
            Self::MinRating(v) => Self::MinRating((*v).min(5)),
            Self::Rating(v) => Self::Rating((*v).min(5)),
            Self::Keyword(s) => {
                Self::Keyword(crate::metadata::normalize_keyword(s).unwrap_or_default())
            }
            Self::Camera(s) => Self::Camera(t(s)),
            Self::Lens(s) => Self::Lens(t(s)),
            Self::Date(s) => Self::Date(t(s)),
            Self::Orientation(s) => Self::Orientation(t(s).to_ascii_lowercase()),
            Self::Text(s) => Self::Text(t(s)),
            other => other.clone(),
        }
    }

    pub fn matches(&self, p: &PhotoFacts) -> bool {
        let contains = |hay: Option<&str>, needle: &str| {
            hay.is_some_and(|h| h.to_lowercase().contains(&needle.to_lowercase()))
        };
        match self {
            Self::MinRating(v) => p.rating >= *v,
            Self::Rating(v) => p.rating == *v,
            Self::Flag(f) => p.flag == *f,
            Self::ColorTag(t) => p.color_tag == *t,
            Self::Keyword(k) => {
                let kl = k.to_lowercase();
                let prefix = format!("{kl}|");
                p.keywords.iter().any(|e| {
                    let el = e.to_lowercase();
                    el == kl || el.starts_with(&prefix) || crate::metadata::keyword_leaf(&el) == kl
                })
            }
            Self::Camera(s) => contains(p.camera.as_deref(), s),
            Self::Lens(s) => contains(p.lens.as_deref(), s),
            Self::IsoAtLeast(v) => p.iso.is_some_and(|i| i >= *v),
            Self::IsoAtMost(v) => p.iso.is_some_and(|i| i <= *v),
            Self::Date(prefix) => p
                .date
                .as_deref()
                .is_some_and(|d| d.starts_with(prefix.as_str())),
            Self::Orientation(o) => p.orientation.as_deref() == Some(o.as_str()),
            Self::Text(s) => {
                let needle = s.to_lowercase();
                p.search_text.contains(&needle)
                    || p.path
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&needle))
            }
        }
    }
}

/// Whether all or any rules must match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    #[default]
    All,
    Any,
}

/// A named, persisted boolean filter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmartAlbum {
    pub name: String,
    #[serde(default)]
    pub match_mode: MatchMode,
    #[serde(default)]
    pub rules: Vec<AlbumRule>,
}

impl SmartAlbum {
    /// Validates and sanitizes an album definition from untrusted input.
    pub fn validated(&self) -> Result<Self, CoreError> {
        let name = sanitize_meta_text(&self.name, MAX_ALBUM_NAME_LEN, false);
        if name.is_empty() {
            return Err(CoreError::Validation("Smart Album name is empty".into()));
        }
        if self.rules.len() > MAX_RULES_PER_ALBUM {
            return Err(CoreError::Validation(format!(
                "Smart Album has too many rules (max {MAX_RULES_PER_ALBUM})"
            )));
        }
        Ok(Self {
            name,
            match_mode: self.match_mode,
            rules: self.rules.iter().map(AlbumRule::sanitized).collect(),
        })
    }

    /// An album with no rules matches every photo.
    pub fn matches(&self, p: &PhotoFacts) -> bool {
        if self.rules.is_empty() {
            return true;
        }
        match self.match_mode {
            MatchMode::All => self.rules.iter().all(|r| r.matches(p)),
            MatchMode::Any => self.rules.iter().any(|r| r.matches(p)),
        }
    }
}

/// Contents of `.darkrune-session.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSettings {
    pub version: u32,
    pub smart_albums: Vec<SmartAlbum>,
}

pub fn session_file_path(folder: &Path) -> PathBuf {
    folder.join(SESSION_FILE_NAME)
}

impl SessionSettings {
    /// Loads `.darkrune-session.json` from `folder` (missing file → empty settings).
    pub fn load(folder: &Path) -> Result<Self, CoreError> {
        let path = session_file_path(folder);
        let Ok(md) = std::fs::symlink_metadata(&path) else {
            return Ok(Self::default());
        };
        if !md.file_type().is_file() || md.len() > MAX_SESSION_FILE_BYTES {
            return Err(CoreError::Validation(format!(
                "Refusing to read '{}' (not a regular file or larger than 1 MiB)",
                path.display()
            )));
        }
        let text = std::fs::read_to_string(&path)?;
        let mut s: Self = serde_json::from_str(&text)?;
        s.smart_albums.truncate(MAX_ALBUMS);
        s.smart_albums = s
            .smart_albums
            .iter()
            .filter_map(|a| a.validated().ok())
            .collect();
        Ok(s)
    }

    /// Atomically writes `.darkrune-session.json` into `folder`.
    pub fn save(&self, folder: &Path) -> Result<PathBuf, CoreError> {
        if !folder.is_dir() {
            return Err(CoreError::Validation(format!(
                "Session folder does not exist: {}",
                folder.display()
            )));
        }
        let path = session_file_path(folder);
        let mut out = self.clone();
        out.version = 1;
        let json = serde_json::to_string_pretty(&out)?;
        atomic_write_bytes(&path, json.as_bytes())?;
        Ok(path)
    }

    pub fn find(&self, name: &str) -> Option<&SmartAlbum> {
        self.smart_albums
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Inserts or replaces (by case-insensitive name) a validated album.
    pub fn upsert(&mut self, album: &SmartAlbum) -> Result<(), CoreError> {
        let album = album.validated()?;
        if let Some(existing) = self
            .smart_albums
            .iter_mut()
            .find(|a| a.name.eq_ignore_ascii_case(&album.name))
        {
            *existing = album;
            return Ok(());
        }
        if self.smart_albums.len() >= MAX_ALBUMS {
            return Err(CoreError::Validation(format!(
                "Too many Smart Albums (max {MAX_ALBUMS})"
            )));
        }
        self.smart_albums.push(album);
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.smart_albums.len();
        self.smart_albums
            .retain(|a| !a.name.eq_ignore_ascii_case(name.trim()));
        before != self.smart_albums.len()
    }
}

/// Parses a compact CLI rule expression: `min_rating=3`, `flag=pick`, `color_tag=red`,
/// `keyword=Places|Paris`, `camera=Z 8`, `lens=50mm`, `iso>=800`, `iso<=3200`, `date=2026-11`,
/// `orientation=portrait`, `text=wedding`, `rating=5`.
pub fn parse_rule_expr(expr: &str) -> Result<AlbumRule, CoreError> {
    let bad = || {
        CoreError::Validation(format!(
            "Invalid rule '{expr}' (e.g. min_rating=3, flag=pick, color_tag=red, keyword=Places|Paris, camera=…, lens=…, iso>=800, iso<=3200, date=2026-11, orientation=portrait, text=…)"
        ))
    };
    if let Some(v) = expr.strip_prefix("iso>=") {
        return v
            .trim()
            .parse()
            .map(AlbumRule::IsoAtLeast)
            .map_err(|_| bad());
    }
    if let Some(v) = expr.strip_prefix("iso<=") {
        return v
            .trim()
            .parse()
            .map(AlbumRule::IsoAtMost)
            .map_err(|_| bad());
    }
    let (k, v) = expr.split_once('=').ok_or_else(bad)?;
    let v = v.trim();
    let rule = match k.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "min_rating" => AlbumRule::MinRating(v.parse().map_err(|_| bad())?),
        "rating" => AlbumRule::Rating(v.parse().map_err(|_| bad())?),
        "flag" => AlbumRule::Flag(match v.to_ascii_lowercase().as_str() {
            "pick" => CullFlag::Pick,
            "reject" => CullFlag::Reject,
            "none" => CullFlag::None,
            _ => return Err(bad()),
        }),
        "color_tag" => AlbumRule::ColorTag(ColorTag::from_cli_str(v).ok_or_else(bad)?),
        "keyword" => AlbumRule::Keyword(v.to_owned()),
        "camera" => AlbumRule::Camera(v.to_owned()),
        "lens" => AlbumRule::Lens(v.to_owned()),
        "date" => AlbumRule::Date(v.to_owned()),
        "orientation" => AlbumRule::Orientation(v.to_ascii_lowercase()),
        "text" => AlbumRule::Text(v.to_owned()),
        _ => return Err(bad()),
    };
    Ok(rule.sanitized())
}

/// JSON description of rule syntax for `dr album` / MCP docs.
pub fn album_rule_schema_json() -> Value {
    json!({
        "match_mode": ["all", "any"],
        "rule_fields": ["min_rating", "rating", "flag", "color_tag", "keyword", "camera", "lens", "iso_at_least", "iso_at_most", "date", "orientation", "text"],
        "example": {
            "name": "Best Paris portraits",
            "match_mode": "all",
            "rules": [
                { "field": "min_rating", "value": 4 },
                { "field": "keyword", "value": "Places|Europe|Paris" },
                { "field": "orientation", "value": "portrait" }
            ]
        },
        "limits": { "max_albums": MAX_ALBUMS, "max_rules": MAX_RULES_PER_ALBUM, "max_name_len": MAX_ALBUM_NAME_LEN }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(name: &str, rating: u8, iso: u32, kw: &[&str], orient: &str) -> PhotoFacts {
        PhotoFacts {
            path: PathBuf::from(name),
            camera: Some("NIKON Z 8".into()),
            lens: None,
            iso: Some(iso),
            date: Some("2026-11-27".into()),
            orientation: Some(orient.into()),
            rating,
            keywords: kw.iter().map(|s| (*s).to_owned()).collect(),
            search_text: name.to_lowercase(),
            ..PhotoFacts::default()
        }
    }

    #[test]
    fn facets_count_buckets_and_keyword_ancestors() {
        let ps = vec![
            facts("a.jpg", 5, 100, &["Places|Europe|Paris"], "portrait"),
            facts(
                "b.jpg",
                3,
                6400,
                &["Places|Europe|Rome", "Food"],
                "landscape",
            ),
        ];
        let f = compute_facets(&ps);
        assert_eq!(f.total, 2);
        assert_eq!(f.camera["NIKON Z 8"], 2);
        assert_eq!(f.lens["unknown"], 2);
        assert_eq!(f.iso["≤200"], 1);
        assert_eq!(f.iso["3201–12800"], 1);
        assert_eq!(f.date["2026-11"], 2);
        assert_eq!(f.keyword["Places"], 2);
        assert_eq!(f.keyword["Places|Europe"], 2);
        assert_eq!(f.keyword["Food"], 1);
        assert_eq!(f.rating["5"], 1);
        assert_eq!(f.orientation["portrait"], 1);
    }

    #[test]
    fn album_rules_all_any() {
        let a = facts(
            "wedding_a.jpg",
            5,
            100,
            &["Places|Europe|Paris"],
            "portrait",
        );
        let b = facts("b.jpg", 2, 3200, &["Food"], "landscape");
        let album = SmartAlbum {
            name: "Best".into(),
            match_mode: MatchMode::All,
            rules: vec![
                parse_rule_expr("min_rating=4").unwrap(),
                parse_rule_expr("keyword=places|europe").unwrap(),
                parse_rule_expr("orientation=Portrait").unwrap(),
            ],
        };
        assert!(album.matches(&a));
        assert!(!album.matches(&b));
        let any = SmartAlbum {
            match_mode: MatchMode::Any,
            rules: vec![
                parse_rule_expr("iso>=3200").unwrap(),
                parse_rule_expr("text=wedding").unwrap(),
            ],
            ..album.clone()
        };
        assert!(any.matches(&a) && any.matches(&b));
        assert!(parse_rule_expr("keyword=Paris").unwrap().matches(&a));
        assert!(parse_rule_expr("keyword=Places").unwrap().matches(&a));
        assert!(!parse_rule_expr("camera=canon").unwrap().matches(&a));
        assert!(parse_rule_expr("date=2026-11").unwrap().matches(&a));
        assert!(parse_rule_expr("bogus=1").is_err());
        assert!(parse_rule_expr("min_rating=x").is_err());
    }

    #[test]
    fn catalog_album_filter_restricts_view() {
        let paths = vec![PathBuf::from("/x/a.jpg"), PathBuf::from("/x/b.jpg")];
        let mut cat = crate::session::SessionCatalog::from_paths(None, paths.clone());
        let members: std::collections::HashSet<PathBuf> = [paths[1].clone()].into();
        cat.set_album_filter(Some(("Best".into(), members)));
        assert_eq!(cat.filtered_indices(), vec![1]);
        assert_eq!(cat.active_index, Some(1));
        cat.set_album_filter(None);
        assert_eq!(cat.filtered_indices(), vec![0, 1]);
    }

    #[test]
    fn session_file_roundtrip_and_limits() {
        let d = std::env::temp_dir().join(format!("darkrune_albums_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut s = SessionSettings::load(&d).unwrap();
        assert!(s.smart_albums.is_empty());
        let album = SmartAlbum {
            name: "  Picks\u{0}  ".into(),
            match_mode: MatchMode::All,
            rules: vec![AlbumRule::Flag(CullFlag::Pick)],
        };
        s.upsert(&album).unwrap();
        s.upsert(&SmartAlbum {
            name: "picks".into(),
            ..album.clone()
        })
        .unwrap();
        assert_eq!(s.smart_albums.len(), 1);
        s.save(&d).unwrap();
        let back = SessionSettings::load(&d).unwrap();
        assert_eq!(back.smart_albums[0].name, "picks");
        assert!(back.find("PICKS").is_some());
        let too_many = SmartAlbum {
            name: "x".into(),
            match_mode: MatchMode::All,
            rules: vec![AlbumRule::Rating(1); MAX_RULES_PER_ALBUM + 1],
        };
        assert!(s.upsert(&too_many).is_err());
        assert!(
            s.upsert(&SmartAlbum {
                name: " \u{1} ".into(),
                ..album
            })
            .is_err()
        );
        let json = r#"{"name":"a","rules":[{"field":"nope","value":1}]}"#;
        assert!(serde_json::from_str::<SmartAlbum>(json).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
