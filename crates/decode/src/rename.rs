//! Capture One-style **Batch Rename** for session photos.
//!
//! Reuses the export Dynamic Naming Token engine ([`expand_naming_template`]: `{ImageName}`,
//! `{Counter}`, `{Date}`, `{Camera}`, `{Lens}`, `{ISO}`, `{Variant}`) and adds IPTC tokens
//! (`{Title}`, `{Headline}`, `{Creator}`, `{Copyright}`, `{Credit}`, `{City}`, `{State}`,
//! `{Country}`, `{JobID}`, `{Keyword}`, `{Rating}`, `{ColorTag}`).
//!
//! Safety contract:
//! - Files only ever move within their own directory; expanded stems are sanitized (no
//!   separators, `..`, control characters, or leading dots).
//! - RAW+JPEG (same-stem) siblings are renamed together, keeping their own extensions, along
//!   with each photo's `.rune-edit.json` sidecar and the shared `<stem>.xmp` sidecar.
//! - Planning fails on any collision (existing destination or two sources mapping to one
//!   name); execution never overwrites (hard-link + unlink no-clobber move) and rolls back
//!   the group on failure.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rune_editor_core::{DevelopRecipe, PhotoMeta, metadata::IPTC_FIELDS};
use serde::Serialize;

use crate::export::{NamingContext, expand_naming_template};
use crate::{extract_exif_from_path, is_raw_extension, is_supported_photo};

/// Maximum photos accepted in one batch rename.
pub const MAX_RENAME_BATCH: usize = 10_000;

/// One file move inside a rename group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RenameMove {
    pub from: PathBuf,
    pub to: PathBuf,
    /// `photo`, `sidecar`, or `xmp`.
    pub kind: &'static str,
}

/// All moves for one photo group (a single photo or a RAW+JPEG pair).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RenameGroup {
    pub old_stem: String,
    pub new_stem: String,
    pub moves: Vec<RenameMove>,
}

impl RenameGroup {
    pub fn is_noop(&self) -> bool {
        self.moves.iter().all(|m| m.from == m.to)
    }
}

/// Rename planning failures.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RenameError {
    #[error("Not a supported photo file: {0}")]
    NotAPhoto(PathBuf),
    #[error("Destination already exists: {0}")]
    DestinationExists(PathBuf),
    #[error("Two photos would be renamed to the same file: {0}")]
    DuplicateDestination(PathBuf),
    #[error("Too many photos in one batch rename (max {MAX_RENAME_BATCH})")]
    TooMany,
    #[error("Rename failed for {path}: {message}")]
    Io { path: PathBuf, message: String },
}

fn stem_of(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn strip_braces(v: &str) -> String {
    v.chars()
        .map(|c| if c == '{' || c == '}' { '_' } else { c })
        .collect()
}

/// Substitutes IPTC / culling tokens (case-insensitive) before the export token engine runs.
/// Values are brace-stripped so metadata can never inject further tokens.
pub fn expand_iptc_tokens(template: &str, meta: &PhotoMeta) -> String {
    let mut map: HashMap<String, String> = HashMap::new();
    for f in IPTC_FIELDS {
        if !f.token.is_empty() {
            let v = f.get(&meta.iptc);
            map.insert(
                f.token.to_ascii_lowercase(),
                if v.is_empty() {
                    format!("No{}", f.token)
                } else {
                    strip_braces(v)
                },
            );
        }
    }
    let first_kw = meta
        .iptc
        .keywords
        .first()
        .map(|k| strip_braces(rune_editor_core::metadata::keyword_leaf(k)))
        .unwrap_or_else(|| "NoKeyword".to_owned());
    map.insert("keyword".to_owned(), first_kw);
    map.insert("rating".to_owned(), format!("{}star", meta.rating.min(5)));
    map.insert("colortag".to_owned(), meta.color_tag.label().to_owned());

    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let tok = &after[..close];
                match map.get(&tok.trim().to_ascii_lowercase()) {
                    Some(v) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(tok);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Expands a full rename template for one photo group.
pub fn expand_rename_template(
    template: &str,
    representative: &Path,
    meta: &PhotoMeta,
    counter: usize,
) -> String {
    let with_iptc = expand_iptc_tokens(template, meta);
    // Only read EXIF when the template actually uses an EXIF-backed token.
    let lower = template.to_ascii_lowercase();
    let exif = ["{date", "{camera", "{lens", "{iso"]
        .iter()
        .any(|t| lower.contains(t))
        .then(|| extract_exif_from_path(representative))
        .flatten();
    let (camera, lens, iso, date) = match exif {
        Some(ex) => (
            ex.camera_model.unwrap_or_default(),
            ex.lens_model.unwrap_or_default(),
            ex.iso.map(|i| format!("ISO{i}")).unwrap_or_default(),
            ex.date_taken
                .map(|d| d.chars().take(10).collect::<String>().replace(':', "-"))
                .unwrap_or_default(),
        ),
        None => Default::default(),
    };
    let ctx = NamingContext {
        image_name: stem_of(representative),
        counter,
        date,
        camera,
        lens,
        iso,
        variant_index: meta.active_variant_index,
        recipe_name: String::new(),
    };
    expand_naming_template(&with_iptc, &ctx)
}

fn path_taken(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Lowercased stem → supported photo file names, per directory (built once per directory).
type StemIndex = HashMap<String, Vec<std::ffi::OsString>>;

fn index_dir(dir: &Path) -> StemIndex {
    let mut idx: StemIndex = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_file()) && is_supported_photo(&p) {
                idx.entry(stem_of(&p).to_lowercase())
                    .or_default()
                    .push(e.file_name());
            }
        }
    }
    idx
}

/// Lists same-directory, same-stem (case-insensitive) supported photo siblings of `photo`,
/// using a per-directory cache so large folders are listed only once.
fn same_stem_siblings(photo: &Path, cache: &mut HashMap<PathBuf, StemIndex>) -> Vec<PathBuf> {
    let dir = match photo.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => return vec![photo.to_path_buf()],
    };
    let idx = cache.entry(dir.clone()).or_insert_with(|| index_dir(&dir));
    let mut out = vec![photo.to_path_buf()];
    if let Some(names) = idx.get(&stem_of(photo).to_lowercase()) {
        for name in names {
            if photo.file_name() != Some(name.as_os_str()) {
                out.push(photo.with_file_name(name));
            }
        }
    }
    // RAW first so it is the representative for EXIF / metadata.
    out.sort_by_key(|p| (!is_raw_extension(p), p.clone()));
    out
}

/// Builds a collision-checked rename plan. `paths` order defines `{Counter}` order (starting at
/// `start_counter`). No filesystem changes are made.
pub fn plan_batch_rename(
    paths: &[PathBuf],
    template: &str,
    start_counter: usize,
) -> Result<Vec<RenameGroup>, RenameError> {
    if paths.len() > MAX_RENAME_BATCH {
        return Err(RenameError::TooMany);
    }
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut dir_cache: HashMap<PathBuf, StemIndex> = HashMap::new();
    let mut groups_members: Vec<Vec<PathBuf>> = Vec::new();
    for p in paths {
        let is_file = std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file());
        if !is_file || !is_supported_photo(p) {
            return Err(RenameError::NotAPhoto(p.clone()));
        }
        if seen.contains(p) {
            continue;
        }
        let members = same_stem_siblings(p, &mut dir_cache);
        for m in &members {
            seen.insert(m.clone());
        }
        groups_members.push(members);
    }

    let mut groups = Vec::with_capacity(groups_members.len());
    let mut planned_dests: HashSet<PathBuf> = HashSet::new();
    let sources: HashSet<PathBuf> = groups_members.iter().flatten().cloned().collect();
    for (i, members) in groups_members.into_iter().enumerate() {
        let rep = &members[0];
        let meta = members
            .iter()
            .find_map(|m| PhotoMeta::load_sidecar(m).ok().flatten())
            .or_else(|| {
                rune_editor_core::xmp::load_xmp_sidecar(rep)
                    .ok()
                    .flatten()
                    .map(rune_editor_core::xmp::photo_meta_from_xmp)
            })
            .unwrap_or_default();
        let new_stem = expand_rename_template(template, rep, &meta, start_counter + i);
        let old_stem = stem_of(rep);
        let mut moves = Vec::new();
        for m in &members {
            let ext = m
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            let to = m.with_file_name(format!("{new_stem}{ext}"));
            moves.push(RenameMove {
                from: m.clone(),
                to: to.clone(),
                kind: "photo",
            });
            let sc = DevelopRecipe::sidecar_path_for(m);
            if sc.is_file() {
                moves.push(RenameMove {
                    from: sc,
                    to: DevelopRecipe::sidecar_path_for(&to),
                    kind: "sidecar",
                });
            }
        }
        let xmp = rune_editor_core::xmp::xmp_sidecar_path_for(rep);
        if xmp.is_file() {
            moves.push(RenameMove {
                to: xmp.with_file_name(format!("{new_stem}.xmp")),
                from: xmp,
                kind: "xmp",
            });
        }
        for mv in &moves {
            if mv.from == mv.to {
                continue;
            }
            // Case-only renames on case-insensitive volumes resolve to the same file.
            let same_file_case_change =
                mv.from.to_string_lossy().to_lowercase() == mv.to.to_string_lossy().to_lowercase();
            if !planned_dests.insert(mv.to.clone()) {
                return Err(RenameError::DuplicateDestination(mv.to.clone()));
            }
            if path_taken(&mv.to) && !same_file_case_change {
                return Err(RenameError::DestinationExists(mv.to.clone()));
            }
            if sources.contains(&mv.to) && !same_file_case_change {
                return Err(RenameError::DestinationExists(mv.to.clone()));
            }
        }
        groups.push(RenameGroup {
            old_stem,
            new_stem,
            moves,
        });
    }
    Ok(groups)
}

/// No-clobber move within one directory: hard-link then unlink (fails if `to` exists).
/// Falls back to `rename` only for case-only changes of the same file.
fn move_no_clobber(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(from, to) {
        Ok(()) => std::fs::remove_file(from),
        Err(e) => {
            let case_only =
                from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
            if case_only && from != to {
                std::fs::rename(from, to)
            } else if e.kind() == std::io::ErrorKind::AlreadyExists {
                Err(e)
            } else {
                // Filesystems without hard links (exFAT / FAT32 / some SMB shares — common on
                // external photo drives) fail `hard_link` with ENOTSUP/EPERM/EXDEV. Fall back to
                // an exclusive rename that still never clobbers an existing destination.
                rename_exclusive(from, to)
            }
        }
    }
}

/// Atomic no-clobber rename: `renamex_np(RENAME_EXCL)` on macOS. Elsewhere, a
/// check-then-rename fallback (small TOCTOU window, only reached when hard links fail).
#[cfg(target_os = "macos")]
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn renamex_np(
            from: *const std::ffi::c_char,
            to: *const std::ffi::c_char,
            flags: u32,
        ) -> i32;
    }
    const RENAME_EXCL: u32 = 0x0000_0004;
    let invalid = |_| std::io::Error::from(std::io::ErrorKind::InvalidInput);
    let f = CString::new(from.as_os_str().as_bytes()).map_err(invalid)?;
    let t = CString::new(to.as_os_str().as_bytes()).map_err(invalid)?;
    // SAFETY: both pointers are valid NUL-terminated C strings for the duration of the call.
    let rc = unsafe { renamex_np(f.as_ptr(), t.as_ptr(), RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
    }
    std::fs::rename(from, to)
}

/// Executes a plan group by group. A failure rolls back the failing group and stops; groups
/// already completed stay renamed. Returns the number of groups renamed.
pub fn apply_batch_rename(groups: &[RenameGroup]) -> Result<usize, RenameError> {
    let mut done = 0;
    for g in groups {
        if g.is_noop() {
            continue;
        }
        let mut moved: Vec<&RenameMove> = Vec::new();
        for mv in &g.moves {
            if mv.from == mv.to {
                continue;
            }
            if let Err(e) = move_no_clobber(&mv.from, &mv.to) {
                for back in moved.iter().rev() {
                    let _ = move_no_clobber(&back.to, &back.from);
                }
                return Err(RenameError::Io {
                    path: mv.from.clone(),
                    message: e.to_string(),
                });
            }
            moved.push(mv);
        }
        done += 1;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    #[test]
    fn rename_exclusive_never_clobbers() {
        let dir = std::env::temp_dir().join(format!("rune_rename_excl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        let b = dir.join("b.jpg");
        let c = dir.join("c.jpg");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        assert!(super::rename_exclusive(&a, &b).is_err());
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        super::rename_exclusive(&a, &c).unwrap();
        assert!(!a.exists());
        assert_eq!(std::fs::read(&c).unwrap(), b"a");
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rune_rename_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn renames_pairs_with_sidecars_and_iptc_tokens() {
        let d = dir("pairs");
        let raw = d.join("IMG_0001.CR3");
        let jpg = d.join("IMG_0001.JPG");
        let other = d.join("IMG_0002.jpg");
        for p in [&raw, &jpg, &other] {
            std::fs::write(p, b"x").unwrap();
        }
        let mut meta = PhotoMeta::default();
        meta.iptc.creator = "Ada {Counter}/..".into();
        meta.iptc.add_keyword("Places|Paris");
        meta.save_sidecar_in_place(&raw).unwrap();
        rune_editor_core::xmp::write_xmp_sidecar(&raw, &meta, false).unwrap();

        // Passing only the RAW still pulls in its JPEG sibling.
        let plan = plan_batch_rename(
            &[raw.clone(), other.clone()],
            "{Creator}_{Keyword}_{Counter}",
            1,
        )
        .unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].new_stem, "Ada_Counter_Paris_0001");
        assert!(plan[0].moves.iter().any(|m| m.kind == "xmp"));
        assert!(plan[0].moves.iter().any(|m| m.kind == "sidecar"));
        assert_eq!(
            plan[0].moves.iter().filter(|m| m.kind == "photo").count(),
            2
        );
        assert_eq!(plan[1].new_stem, "NoCreator_NoKeyword_0002");

        assert_eq!(apply_batch_rename(&plan).unwrap(), 2);
        let s = &plan[0].new_stem;
        assert!(d.join(format!("{s}.CR3")).is_file());
        assert!(d.join(format!("{s}.JPG")).is_file());
        assert!(d.join(format!("{s}.xmp")).is_file());
        let moved = PhotoMeta::load_sidecar(&d.join(format!("{s}.CR3")))
            .unwrap()
            .unwrap();
        assert_eq!(moved.iptc.creator, "Ada {Counter}/..");
        assert!(!raw.exists() && !jpg.exists() && !other.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn collisions_and_traversal_are_rejected() {
        let d = dir("coll");
        let a = d.join("a.jpg");
        let b = d.join("b.jpg");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        // Same fixed name for two photos.
        assert!(matches!(
            plan_batch_rename(&[a.clone(), b.clone()], "fixed", 1),
            Err(RenameError::DuplicateDestination(_))
        ));
        // Existing destination is never overwritten.
        std::fs::write(d.join("taken.jpg"), b"t").unwrap();
        assert!(matches!(
            plan_batch_rename(std::slice::from_ref(&a), "taken", 1),
            Err(RenameError::DestinationExists(_))
        ));
        // Swapping onto another source is refused.
        assert!(plan_batch_rename(&[a.clone(), b.clone()], "b", 1).is_err());
        // Traversal / separators are sanitized into a same-directory stem.
        let plan = plan_batch_rename(std::slice::from_ref(&a), "../../etc/{ImageName}", 1).unwrap();
        assert_eq!(plan[0].moves[0].to.parent(), Some(d.as_path()));
        assert!(!plan[0].new_stem.contains('/'));
        // Non-photos are rejected.
        std::fs::write(d.join("notes.txt"), b"n").unwrap();
        assert!(matches!(
            plan_batch_rename(&[d.join("notes.txt")], "x", 1),
            Err(RenameError::NotAPhoto(_))
        ));
        assert_eq!(std::fs::read(&a).unwrap(), b"a");
        assert_eq!(std::fs::read(d.join("taken.jpg")).unwrap(), b"t");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_clobber_move_never_overwrites() {
        let d = dir("noclobber");
        std::fs::write(d.join("x.jpg"), b"x").unwrap();
        std::fs::write(d.join("y.jpg"), b"y").unwrap();
        assert!(move_no_clobber(&d.join("x.jpg"), &d.join("y.jpg")).is_err());
        assert_eq!(std::fs::read(d.join("y.jpg")).unwrap(), b"y");
        assert_eq!(std::fs::read(d.join("x.jpg")).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&d);
    }
}
