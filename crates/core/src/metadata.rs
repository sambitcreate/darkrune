//! IPTC / descriptive metadata model (Capture One Metadata & Keywords tool parity).
//!
//! `IptcMeta` lives inside the `.darkrune-edit.json` sidecar (`PhotoMeta.iptc`) and is the single
//! source of truth for the GUI Metadata inspector, `dr meta`, MCP `darkrune_metadata`, XMP sidecar
//! sync (`crate::xmp`), and metadata embedding on export.
//!
//! Every text field is registered once in [`IPTC_FIELDS`] (id, label, XMP property, length cap),
//! mirroring the develop `SCALAR_PARAMS` registry, so all three surfaces stay 1:1.
//!
//! Keywords are hierarchical, stored as `|`-separated paths (`Places|Europe|Paris`, Lightroom
//! `lr:hierarchicalSubject` convention).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::CoreError;
use crate::patch::{EditActor, FieldDiff};
use crate::session::PhotoMeta;

/// Maximum number of keywords stored per photo.
pub const MAX_KEYWORDS: usize = 256;
/// Maximum characters per keyword hierarchy segment.
pub const MAX_KEYWORD_SEGMENT_LEN: usize = 128;
/// Maximum hierarchy depth of a single keyword (`A|B|C|…`).
pub const MAX_KEYWORD_DEPTH: usize = 8;
/// Hierarchy separator used for stored keywords.
pub const KEYWORD_SEPARATOR: char = '|';

/// Descriptive IPTC Core / Extension metadata stored in the `.darkrune-edit.json` sidecar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IptcMeta {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub headline: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub caption: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub creator: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub creator_job_title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub copyright: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub credit: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub usage_terms: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub city: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub country: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub job_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    /// Hierarchical keywords (`|`-separated paths), de-duplicated case-insensitively.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

/// XMP property a field maps to: `(namespace prefix, local name, kind)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmpKind {
    /// Simple text property (`<ns:prop>value</ns:prop>`).
    Simple,
    /// Language alternative (`rdf:Alt` with `xml:lang="x-default"`).
    LangAlt,
    /// Ordered array (`rdf:Seq`) holding a single value.
    Seq,
}

/// Registry entry describing one descriptive text field.
#[derive(Clone, Copy, Debug)]
pub struct IptcFieldSpec {
    /// Canonical id used by CLI (`--set title=…`) and MCP (`set: {title: …}`).
    pub id: &'static str,
    /// Human label for the GUI inspector.
    pub label: &'static str,
    /// Maximum characters retained after sanitization.
    pub max_len: usize,
    /// Whether line breaks are preserved (caption / instructions / usage terms).
    pub multiline: bool,
    /// XMP namespace prefix (`dc`, `photoshop`, `Iptc4xmpCore`, `xmpRights`).
    pub xmp_ns: &'static str,
    /// XMP local property name.
    pub xmp_name: &'static str,
    pub xmp_kind: XmpKind,
    /// Naming-token alias (`{Title}`), empty when the field is not a rename token.
    pub token: &'static str,
    get: fn(&IptcMeta) -> &String,
    get_mut: fn(&mut IptcMeta) -> &mut String,
}

impl IptcFieldSpec {
    pub fn get<'a>(&self, m: &'a IptcMeta) -> &'a str {
        (self.get)(m).as_str()
    }

    pub fn get_mut<'a>(&self, m: &'a mut IptcMeta) -> &'a mut String {
        (self.get_mut)(m)
    }
}

macro_rules! field {
    ($id:literal, $label:literal, $max:expr, $multi:expr, $ns:literal, $name:literal, $kind:expr, $token:literal, $f:ident) => {
        IptcFieldSpec {
            id: $id,
            label: $label,
            max_len: $max,
            multiline: $multi,
            xmp_ns: $ns,
            xmp_name: $name,
            xmp_kind: $kind,
            token: $token,
            get: |m| &m.$f,
            get_mut: |m| &mut m.$f,
        }
    };
}

/// Single-source registry of every descriptive text field (order = GUI order).
pub const IPTC_FIELDS: &[IptcFieldSpec] = &[
    field!(
        "title",
        "Title",
        256,
        false,
        "dc",
        "title",
        XmpKind::LangAlt,
        "Title",
        title
    ),
    field!(
        "headline",
        "Headline",
        256,
        false,
        "photoshop",
        "Headline",
        XmpKind::Simple,
        "Headline",
        headline
    ),
    field!(
        "caption",
        "Caption",
        2000,
        true,
        "dc",
        "description",
        XmpKind::LangAlt,
        "",
        caption
    ),
    field!(
        "creator",
        "Creator",
        128,
        false,
        "dc",
        "creator",
        XmpKind::Seq,
        "Creator",
        creator
    ),
    field!(
        "creator_job_title",
        "Creator Job Title",
        128,
        false,
        "photoshop",
        "AuthorsPosition",
        XmpKind::Simple,
        "",
        creator_job_title
    ),
    field!(
        "copyright",
        "Copyright",
        256,
        false,
        "dc",
        "rights",
        XmpKind::LangAlt,
        "Copyright",
        copyright
    ),
    field!(
        "credit",
        "Credit Line",
        128,
        false,
        "photoshop",
        "Credit",
        XmpKind::Simple,
        "Credit",
        credit
    ),
    field!(
        "source",
        "Source",
        128,
        false,
        "photoshop",
        "Source",
        XmpKind::Simple,
        "",
        source
    ),
    field!(
        "usage_terms",
        "Usage Terms",
        1000,
        true,
        "xmpRights",
        "UsageTerms",
        XmpKind::LangAlt,
        "",
        usage_terms
    ),
    field!(
        "city",
        "City",
        128,
        false,
        "photoshop",
        "City",
        XmpKind::Simple,
        "City",
        city
    ),
    field!(
        "state",
        "State / Province",
        128,
        false,
        "photoshop",
        "State",
        XmpKind::Simple,
        "State",
        state
    ),
    field!(
        "country",
        "Country",
        128,
        false,
        "photoshop",
        "Country",
        XmpKind::Simple,
        "Country",
        country
    ),
    field!(
        "job_id",
        "Job Identifier",
        128,
        false,
        "photoshop",
        "TransmissionReference",
        XmpKind::Simple,
        "JobID",
        job_id
    ),
    field!(
        "instructions",
        "Instructions",
        1000,
        true,
        "photoshop",
        "Instructions",
        XmpKind::Simple,
        "",
        instructions
    ),
];

/// Looks up a field spec by canonical id (case-insensitive, `-` accepted for `_`, plus aliases).
pub fn find_iptc_field(id: &str) -> Option<&'static IptcFieldSpec> {
    let norm = id.trim().to_ascii_lowercase().replace('-', "_");
    let canonical = match norm.as_str() {
        "description" => "caption",
        "author" | "byline" | "artist" => "creator",
        "rights" | "copyright_notice" => "copyright",
        "credit_line" => "credit",
        "province" => "state",
        "job" | "transmission_reference" => "job_id",
        "author_position" | "job_title" => "creator_job_title",
        other => other,
    };
    IPTC_FIELDS.iter().find(|f| f.id == canonical)
}

/// Strips control characters (keeping `\n` when `multiline`), normalizes `\r\n`, trims, and
/// truncates to `max_len` characters.
pub fn sanitize_meta_text(raw: &str, max_len: usize, multiline: bool) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len * 4));
    let mut count = 0usize;
    let mut prev_cr = false;
    for ch in raw.chars() {
        if count >= max_len {
            break;
        }
        let mapped = match ch {
            '\r' => {
                prev_cr = true;
                if multiline { Some('\n') } else { Some(' ') }
            }
            '\n' if prev_cr => {
                prev_cr = false;
                None
            }
            '\n' => Some(if multiline { '\n' } else { ' ' }),
            '\t' => Some(' '),
            // Unicode bidi overrides & zero-width controls are stripped like C0/C1 controls.
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => None,
            '\u{FEFF}' => None,
            c if c.is_control() => None,
            c => Some(c),
        };
        if ch != '\r' {
            prev_cr = false;
        }
        if let Some(c) = mapped {
            out.push(c);
            count += 1;
        }
    }
    out.trim().to_owned()
}

/// Normalizes one hierarchical keyword: trims each `|` segment (also accepting `>` as a
/// separator), strips control characters, drops empty segments, and caps segment length & depth.
/// Returns `None` if nothing usable remains.
pub fn normalize_keyword(raw: &str) -> Option<String> {
    let segments: Vec<String> = raw
        .split(['|', '>'])
        .map(|seg| sanitize_meta_text(seg, MAX_KEYWORD_SEGMENT_LEN, false))
        .filter(|seg| !seg.is_empty())
        .take(MAX_KEYWORD_DEPTH)
        .collect();
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("|"))
    }
}

/// Returns the ancestor chain of a hierarchical keyword
/// (`A|B|C` → `["A", "A|B", "A|B|C"]`).
pub fn keyword_ancestors(keyword: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for seg in keyword.split(KEYWORD_SEPARATOR) {
        if !acc.is_empty() {
            acc.push(KEYWORD_SEPARATOR);
        }
        acc.push_str(seg);
        out.push(acc.clone());
    }
    out
}

/// Returns the leaf segment of a hierarchical keyword (`A|B|C` → `C`).
pub fn keyword_leaf(keyword: &str) -> &str {
    keyword.rsplit(KEYWORD_SEPARATOR).next().unwrap_or(keyword)
}

impl IptcMeta {
    pub fn is_empty(&self) -> bool {
        self.keywords.is_empty() && IPTC_FIELDS.iter().all(|f| f.get(self).is_empty())
    }

    /// Returns a copy with every field sanitized and keywords normalized / de-duplicated / capped.
    pub fn sanitized(&self) -> Self {
        let mut out = Self::default();
        for f in IPTC_FIELDS {
            *f.get_mut(&mut out) = sanitize_meta_text(f.get(self), f.max_len, f.multiline);
        }
        for k in &self.keywords {
            out.add_keyword(k);
        }
        out
    }

    /// Adds a keyword (normalized, case-insensitive de-dup). Returns `true` if added.
    pub fn add_keyword(&mut self, raw: &str) -> bool {
        let Some(k) = normalize_keyword(raw) else {
            return false;
        };
        if self.keywords.len() >= MAX_KEYWORDS
            || self.keywords.iter().any(|e| e.eq_ignore_ascii_case(&k))
        {
            return false;
        }
        self.keywords.push(k);
        true
    }

    /// Removes keywords matching `raw` case-insensitively: an exact hierarchy path, every
    /// descendant of that path, or (for a bare single-segment name) any keyword whose leaf matches.
    /// Returns the number removed.
    pub fn remove_keyword(&mut self, raw: &str) -> usize {
        let Some(k) = normalize_keyword(raw) else {
            return 0;
        };
        let k_lower = k.to_lowercase();
        let prefix = format!("{k_lower}|");
        let bare = !k.contains(KEYWORD_SEPARATOR);
        let before = self.keywords.len();
        self.keywords.retain(|e| {
            let el = e.to_lowercase();
            let hit =
                el == k_lower || el.starts_with(&prefix) || (bare && keyword_leaf(&el) == k_lower);
            !hit
        });
        before - self.keywords.len()
    }

    /// Flattened keyword list with ancestor expansion (Lightroom / Capture One `dc:subject`
    /// convention): every hierarchy segment appears once, in first-seen order.
    pub fn flat_keywords(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for k in &self.keywords {
            for seg in k.split(KEYWORD_SEPARATOR) {
                if !out.iter().any(|e| e.eq_ignore_ascii_case(seg)) {
                    out.push(seg.to_owned());
                }
            }
        }
        out
    }

    /// Full hierarchical keyword list with every ancestor path expanded (for
    /// `lr:hierarchicalSubject` and faceted keyword counts).
    pub fn hierarchical_keywords_expanded(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for k in &self.keywords {
            for a in keyword_ancestors(k) {
                if !out.iter().any(|e| e.eq_ignore_ascii_case(&a)) {
                    out.push(a);
                }
            }
        }
        out
    }

    /// Reads a text field by registry id.
    pub fn get_field(&self, id: &str) -> Result<&str, CoreError> {
        find_iptc_field(id)
            .map(|f| f.get(self))
            .ok_or_else(|| unknown_field(id))
    }

    /// Writes a sanitized text field by registry id (empty string clears it).
    pub fn set_field(&mut self, id: &str, value: &str) -> Result<(), CoreError> {
        let f = find_iptc_field(id).ok_or_else(|| unknown_field(id))?;
        *f.get_mut(self) = sanitize_meta_text(value, f.max_len, f.multiline);
        Ok(())
    }

    /// Structured JSON view (all fields, including empty ones, plus flat/expanded keywords).
    pub fn to_json(&self) -> Value {
        let mut fields = serde_json::Map::new();
        for f in IPTC_FIELDS {
            fields.insert(f.id.to_owned(), json!(f.get(self)));
        }
        json!({
            "fields": fields,
            "keywords": self.keywords,
            "flat_keywords": self.flat_keywords(),
        })
    }

    /// Case-insensitive substring search across all text fields and keywords.
    pub fn matches_query(&self, query_lower: &str) -> bool {
        if query_lower.is_empty() {
            return true;
        }
        IPTC_FIELDS
            .iter()
            .any(|f| f.get(self).to_lowercase().contains(query_lower))
            || self
                .keywords
                .iter()
                .any(|k| k.to_lowercase().contains(query_lower))
    }
}

fn unknown_field(id: &str) -> CoreError {
    let valid: Vec<&str> = IPTC_FIELDS.iter().map(|f| f.id).collect();
    CoreError::Validation(format!(
        "Unknown metadata field '{id}'. Valid fields: {}",
        valid.join(", ")
    ))
}

/// Sparse metadata mutation shared by GUI, `dr meta set`, and MCP `darkrune_metadata`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MetaPatch {
    /// Field id → new value (`""` clears).
    pub set: BTreeMap<String, String>,
    /// Replace the full keyword list.
    pub keywords: Option<Vec<String>>,
    /// Keywords to add (after `keywords` replacement / `clear_keywords`).
    pub add_keywords: Vec<String>,
    /// Keywords (or hierarchy prefixes / bare leaf names) to remove.
    pub remove_keywords: Vec<String>,
    /// Clear all keywords before adding.
    pub clear_keywords: bool,
}

/// Hard cap on the number of entries accepted in a single patch (untrusted MCP input).
pub const MAX_PATCH_ENTRIES: usize = 512;

impl MetaPatch {
    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
            && self.keywords.is_none()
            && self.add_keywords.is_empty()
            && self.remove_keywords.is_empty()
            && !self.clear_keywords
    }

    /// Validates field ids and size caps without mutating anything.
    pub fn validate(&self) -> Result<(), CoreError> {
        let total = self.set.len()
            + self.keywords.as_ref().map_or(0, Vec::len)
            + self.add_keywords.len()
            + self.remove_keywords.len();
        if total > MAX_PATCH_ENTRIES {
            return Err(CoreError::Validation(format!(
                "Metadata patch too large ({total} entries > {MAX_PATCH_ENTRIES})"
            )));
        }
        for id in self.set.keys() {
            if find_iptc_field(id).is_none() {
                return Err(unknown_field(id));
            }
        }
        for v in self.set.values() {
            if v.len() > 64 * 1024 {
                return Err(CoreError::Validation(
                    "Metadata field value exceeds 64 KiB".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Applies this patch to `iptc`, returning per-field diffs (empty when nothing changed).
    pub fn apply(&self, iptc: &mut IptcMeta) -> Result<Vec<FieldDiff>, CoreError> {
        self.validate()?;
        let before = iptc.clone();
        for (id, value) in &self.set {
            iptc.set_field(id, value)?;
        }
        if self.clear_keywords {
            iptc.keywords.clear();
        }
        if let Some(list) = &self.keywords {
            iptc.keywords.clear();
            for k in list {
                iptc.add_keyword(k);
            }
        }
        for k in &self.remove_keywords {
            iptc.remove_keyword(k);
        }
        for k in &self.add_keywords {
            iptc.add_keyword(k);
        }
        Ok(iptc_diffs(&before, iptc))
    }
}

/// Computes `meta.<field>` diffs between two IPTC states (for provenance history).
pub fn iptc_diffs(before: &IptcMeta, after: &IptcMeta) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    for f in IPTC_FIELDS {
        if f.get(before) != f.get(after) {
            diffs.push(FieldDiff {
                field: format!("meta.{}", f.id),
                before: json!(f.get(before)),
                after: json!(f.get(after)),
            });
        }
    }
    if before.keywords != after.keywords {
        diffs.push(FieldDiff {
            field: "meta.keywords".to_owned(),
            before: json!(before.keywords),
            after: json!(after.keywords),
        });
    }
    diffs
}

/// Applies `patch` to `meta.iptc` and appends a provenance history entry when anything changed.
/// The caller persists with `save_sidecar_in_place` (which advances `revision`).
pub fn apply_meta_patch(
    meta: &mut PhotoMeta,
    patch: &MetaPatch,
    actor: EditActor,
) -> Result<Vec<FieldDiff>, CoreError> {
    let diffs = patch.apply(&mut meta.iptc)?;
    if !diffs.is_empty() {
        let summary = format!("Metadata edit ({} field(s))", diffs.len());
        meta.push_history(actor, summary, diffs.clone(), None);
    }
    Ok(diffs)
}

/// Options for [`apply_meta_patch_to_file`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MetaWriteOptions {
    /// Compute the result without writing anything.
    pub dry_run: bool,
    /// Also sync a `<stem>.xmp` sidecar (opt-in).
    pub write_xmp: bool,
    /// Allow replacing an `.xmp` sidecar written by another application.
    pub xmp_overwrite_foreign: bool,
}

/// Outcome of a file-level metadata mutation.
#[derive(Clone, Debug)]
pub struct MetaFileResult {
    pub meta: PhotoMeta,
    pub diffs: Vec<FieldDiff>,
    pub sidecar: Option<std::path::PathBuf>,
    pub xmp: Option<std::path::PathBuf>,
}

/// Loads the `.darkrune-edit.json` sidecar next to `photo` (refusing to clobber a corrupt one),
/// applies `patch`, records history, and atomically saves (advancing `revision`) when anything
/// changed. Optionally syncs the `<stem>.xmp` sidecar. Never touches the photo itself.
pub fn apply_meta_patch_to_file(
    photo: &std::path::Path,
    patch: &MetaPatch,
    actor: EditActor,
    opts: MetaWriteOptions,
) -> Result<MetaFileResult, CoreError> {
    if !photo.is_file() {
        return Err(CoreError::Validation(format!(
            "Photo not found or not a regular file: {}",
            photo.display()
        )));
    }
    let mut meta = match PhotoMeta::load_sidecar(photo) {
        Ok(Some(m)) => m,
        Ok(None) => match crate::xmp::load_xmp_sidecar(photo) {
            Ok(Some(data)) => crate::xmp::photo_meta_from_xmp(data),
            _ => PhotoMeta::default(),
        },
        Err(e) => {
            return Err(CoreError::CorruptSidecar {
                path: crate::DevelopRecipe::sidecar_path_for(photo),
                message: e.to_string(),
            });
        }
    };
    let diffs = apply_meta_patch(&mut meta, patch, actor)?;
    let mut sidecar = None;
    let mut xmp = None;
    if !opts.dry_run {
        if !diffs.is_empty() {
            sidecar = Some(meta.save_sidecar_in_place(photo)?);
        }
        if opts.write_xmp {
            xmp = Some(crate::xmp::write_xmp_sidecar(
                photo,
                &meta,
                opts.xmp_overwrite_foreign,
            )?);
        }
    }
    Ok(MetaFileResult {
        meta,
        diffs,
        sidecar,
        xmp,
    })
}

/// Which parts of the metadata a Copy/Apply operation transfers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetaCopyOptions {
    /// Restrict to these field ids (`None` = all text fields).
    pub fields: Option<Vec<String>>,
    /// Copy keywords as well.
    pub keywords: bool,
    /// Merge keywords into the destination instead of replacing them.
    pub merge_keywords: bool,
    /// Skip empty source fields instead of clearing the destination field.
    pub skip_empty: bool,
}

/// Builds the patch that "Copy metadata to selection" applies to each destination photo.
pub fn copy_patch_from(src: &IptcMeta, opts: &MetaCopyOptions) -> Result<MetaPatch, CoreError> {
    let mut patch = MetaPatch::default();
    let ids: Vec<&'static IptcFieldSpec> = match &opts.fields {
        None => IPTC_FIELDS.iter().collect(),
        Some(list) => list
            .iter()
            .map(|id| find_iptc_field(id).ok_or_else(|| unknown_field(id)))
            .collect::<Result<_, _>>()?,
    };
    for f in ids {
        let v = f.get(src);
        if opts.skip_empty && v.is_empty() {
            continue;
        }
        patch.set.insert(f.id.to_owned(), v.to_owned());
    }
    if opts.keywords {
        if opts.merge_keywords {
            patch.add_keywords = src.keywords.clone();
        } else {
            patch.keywords = Some(src.keywords.clone());
        }
    }
    Ok(patch)
}

/// JSON descriptor of the metadata schema (`dr schema meta`, MCP tool docs).
pub fn iptc_schema_json() -> Value {
    let fields: Vec<Value> = IPTC_FIELDS
        .iter()
        .map(|f| {
            json!({
                "id": f.id,
                "label": f.label,
                "max_len": f.max_len,
                "multiline": f.multiline,
                "xmp": format!("{}:{}", f.xmp_ns, f.xmp_name),
                "token": if f.token.is_empty() { Value::Null } else { json!(format!("{{{}}}", f.token)) },
            })
        })
        .collect();
    json!({
        "fields": fields,
        "keywords": {
            "separator": "|",
            "max_keywords": MAX_KEYWORDS,
            "max_depth": MAX_KEYWORD_DEPTH,
            "max_segment_len": MAX_KEYWORD_SEGMENT_LEN,
            "example": "Places|Europe|Paris",
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_covers_all_text_fields() {
        // Every String field of IptcMeta must be registered (serialize a fully populated struct).
        let mut m = IptcMeta::default();
        for f in IPTC_FIELDS {
            *f.get_mut(&mut m) = format!("v-{}", f.id);
        }
        let v = serde_json::to_value(&m).unwrap();
        let obj = v.as_object().unwrap();
        // keywords omitted (empty) → every other key must be registered.
        assert_eq!(obj.len(), IPTC_FIELDS.len());
        for f in IPTC_FIELDS {
            assert_eq!(obj[f.id], json!(format!("v-{}", f.id)), "{}", f.id);
        }
        let ids: std::collections::HashSet<_> = IPTC_FIELDS.iter().map(|f| f.id).collect();
        assert_eq!(ids.len(), IPTC_FIELDS.len(), "duplicate ids");
    }

    #[test]
    fn sanitize_strips_controls_and_caps_length() {
        assert_eq!(sanitize_meta_text("  a\u{0}b\u{7}c  ", 10, false), "abc");
        assert_eq!(sanitize_meta_text("l1\r\nl2\nl3", 50, true), "l1\nl2\nl3");
        assert_eq!(sanitize_meta_text("l1\r\nl2", 50, false), "l1 l2");
        assert_eq!(sanitize_meta_text("x\u{202E}evil", 50, false), "xevil");
        assert_eq!(
            sanitize_meta_text(&"é".repeat(500), 256, false)
                .chars()
                .count(),
            256
        );
    }

    #[test]
    fn keyword_normalization_and_hierarchy() {
        assert_eq!(
            normalize_keyword(" Places | Europe ||Paris ").as_deref(),
            Some("Places|Europe|Paris")
        );
        assert_eq!(normalize_keyword("A > B").as_deref(), Some("A|B"));
        assert_eq!(normalize_keyword(" | \u{1} | "), None);
        let deep = (0..20).map(|i| i.to_string()).collect::<Vec<_>>().join("|");
        assert_eq!(
            normalize_keyword(&deep).unwrap().split('|').count(),
            MAX_KEYWORD_DEPTH
        );
        assert_eq!(
            keyword_ancestors("A|B|C"),
            vec!["A".to_owned(), "A|B".to_owned(), "A|B|C".to_owned()]
        );
        assert_eq!(keyword_leaf("A|B|C"), "C");

        let mut m = IptcMeta::default();
        assert!(m.add_keyword("Places|Europe|Paris"));
        assert!(!m.add_keyword("places|europe|paris"));
        assert!(m.add_keyword("Places|Europe|Rome"));
        assert!(m.add_keyword("Travel"));
        assert_eq!(
            m.flat_keywords(),
            vec!["Places", "Europe", "Paris", "Rome", "Travel"]
        );
        assert_eq!(
            m.hierarchical_keywords_expanded(),
            vec![
                "Places",
                "Places|Europe",
                "Places|Europe|Paris",
                "Places|Europe|Rome",
                "Travel"
            ]
        );
        // Bare leaf removal.
        assert_eq!(m.remove_keyword("rome"), 1);
        // Prefix removal removes descendants.
        assert_eq!(m.remove_keyword("Places"), 1);
        assert_eq!(m.keywords, vec!["Travel"]);
    }

    #[test]
    fn keyword_cap_enforced() {
        let mut m = IptcMeta::default();
        for i in 0..(MAX_KEYWORDS + 50) {
            m.add_keyword(&format!("k{i}"));
        }
        assert_eq!(m.keywords.len(), MAX_KEYWORDS);
    }

    #[test]
    fn patch_apply_records_history_and_rejects_unknown() {
        let mut meta = PhotoMeta::default();
        let mut patch = MetaPatch::default();
        patch.set.insert("title".into(), "Sunset".into());
        patch.set.insert("author".into(), "Ada".into());
        patch.add_keywords = vec!["Places|Paris".into()];
        let diffs = apply_meta_patch(&mut meta, &patch, EditActor::Human).unwrap();
        assert_eq!(diffs.len(), 3);
        assert_eq!(meta.iptc.title, "Sunset");
        assert_eq!(meta.iptc.creator, "Ada");
        assert_eq!(meta.history.len(), 1);
        // No-op patch adds no history.
        apply_meta_patch(&mut meta, &patch, EditActor::Human).unwrap();
        assert_eq!(meta.history.len(), 1);

        let mut bad = MetaPatch::default();
        bad.set.insert("exposure".into(), "1".into());
        assert!(apply_meta_patch(&mut meta, &bad, EditActor::Human).is_err());
        assert!(serde_json::from_str::<MetaPatch>(r#"{"sett":{}}"#).is_err());
    }

    #[test]
    fn copy_patch_merges_or_replaces() {
        let mut src = IptcMeta {
            creator: "Ada".into(),
            ..IptcMeta::default()
        };
        src.add_keyword("A|B");
        let mut dst = IptcMeta {
            title: "Keep".into(),
            ..IptcMeta::default()
        };
        dst.add_keyword("C");
        let p = copy_patch_from(
            &src,
            &MetaCopyOptions {
                fields: Some(vec!["creator".into()]),
                keywords: true,
                merge_keywords: true,
                skip_empty: true,
            },
        )
        .unwrap();
        p.apply(&mut dst).unwrap();
        assert_eq!(dst.title, "Keep");
        assert_eq!(dst.creator, "Ada");
        assert_eq!(dst.keywords, vec!["C", "A|B"]);
    }

    #[test]
    fn sidecar_roundtrip_backward_compatible() {
        // Old sidecar without `iptc` still loads.
        let mut old: Value = serde_json::to_value(PhotoMeta::default()).unwrap();
        old.as_object_mut().unwrap().remove("iptc");
        let m = PhotoMeta::from_sidecar_json(&old.to_string()).unwrap();
        assert!(m.iptc.is_empty());
        // Empty iptc is not serialized.
        let s = serde_json::to_string(&PhotoMeta::default()).unwrap();
        assert!(!s.contains("iptc"));
        let mut meta = PhotoMeta::default();
        meta.iptc.title = "T".into();
        let s = serde_json::to_string(&meta).unwrap();
        let back = PhotoMeta::from_sidecar_json(&s).unwrap();
        assert_eq!(back.iptc.title, "T");
    }
}
