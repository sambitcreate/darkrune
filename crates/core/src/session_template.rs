//! Capture One-style **Session Templates** (Session Builder).
//!
//! A [`SessionTemplate`] captures the *structure and defaults* of a session — the four standard
//! folder names (`Capture`/`Selects`/`Output`/`Trash`), up to [`MAX_EXTRA_FOLDERS`] extra
//! subfolders, an optional default User Style to auto-apply on import / hot-folder ingest, a
//! default export recipe name + naming template, Smart Album definitions to seed
//! `.darkrune-session.json`, and default IPTC fields (creator / copyright / …) to stamp on import.
//!
//! Templates are stored as JSON under `~/.config/darkrune/session_templates/<slug>.json`
//! (atomic temp-dotfile + `sync_all` + `rename`, size-capped reads, slug-validated names).
//! A read-only built-in `Default` template matches today's `dr session init` layout.
//!
//! Creating a session from a template **never overwrites** existing folders or files: existing
//! real directories are reused, symlinks / files in their place are rejected, and the session
//! files (`.darkrune-session.json`, `.darkrune-session-template.json`) are written atomically with
//! no-clobber semantics (temp file + `hard_link`).

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::CoreError;
use crate::albums::{MAX_ALBUMS, SESSION_FILE_NAME, SessionSettings, SmartAlbum};
use crate::metadata::{IPTC_FIELDS, IptcMeta, sanitize_meta_text};
use crate::session::atomic_write_bytes;
use crate::styles::sanitize_style_slug;

/// Current on-disk template schema version.
pub const SESSION_TEMPLATE_VERSION: u32 = 1;
/// Maximum number of extra (non-standard) subfolders a template may declare.
pub const MAX_EXTRA_FOLDERS: usize = 16;
/// Maximum length (characters) of a single folder name.
pub const MAX_FOLDER_NAME_LEN: usize = 64;
/// Maximum template file size accepted on read.
pub const MAX_TEMPLATE_BYTES: u64 = 256 * 1024;
/// Maximum number of templates listed from a directory.
pub const MAX_TEMPLATES: usize = 256;
/// Name of the built-in, read-only template.
pub const DEFAULT_TEMPLATE_NAME: &str = "Default";
/// Per-session file recording the template defaults applied at creation time.
pub const SESSION_TEMPLATE_DEFAULTS_FILE: &str = ".darkrune-session-template.json";
/// Environment variable overriding the templates directory.
pub const DARKRUNE_SESSION_TEMPLATES_DIR_ENV: &str = "DARKRUNE_SESSION_TEMPLATES_DIR";

const MAX_TEXT_LEN: usize = 256;
const MAX_DESCRIPTION_LEN: usize = 1024;

/// Names of the four standard Capture One session folders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionFolderNames {
    pub capture: String,
    pub selects: String,
    pub output: String,
    pub trash: String,
}

impl Default for SessionFolderNames {
    fn default() -> Self {
        Self {
            capture: "Capture".to_owned(),
            selects: "Selects".to_owned(),
            output: "Output".to_owned(),
            trash: "Trash".to_owned(),
        }
    }
}

impl SessionFolderNames {
    fn as_array(&self) -> [&str; 4] {
        [&self.capture, &self.selects, &self.output, &self.trash]
    }
}

/// A named, versioned session structure + defaults definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionTemplate {
    pub version: u32,
    pub name: String,
    pub description: String,
    pub folders: SessionFolderNames,
    /// Extra single-component subfolders created under the session root.
    pub extra_folders: Vec<String>,
    /// User Style (or built-in preset id) auto-applied on import / hot-folder ingest.
    pub default_style: Option<String>,
    /// Default export recipe name for the session.
    pub default_export_recipe: Option<String>,
    /// Default output naming template (e.g. `{name}_{counter:4}`).
    pub naming_template: Option<String>,
    /// Smart Albums seeded into `.darkrune-session.json`.
    pub smart_albums: Vec<SmartAlbum>,
    /// IPTC fields stamped onto imported photos when the photo's field is empty.
    pub default_iptc: IptcMeta,
}

impl Default for SessionTemplate {
    fn default() -> Self {
        Self {
            version: SESSION_TEMPLATE_VERSION,
            name: DEFAULT_TEMPLATE_NAME.to_owned(),
            description: "Standard Capture One 4-folder session (Capture/Selects/Output/Trash)."
                .to_owned(),
            folders: SessionFolderNames::default(),
            extra_folders: Vec::new(),
            default_style: None,
            default_export_recipe: None,
            naming_template: None,
            smart_albums: Vec::new(),
            default_iptc: IptcMeta::default(),
        }
    }
}

/// Returns the built-in, read-only `Default` template (identical to `dr session init`).
pub fn builtin_default_template() -> SessionTemplate {
    SessionTemplate::default()
}

/// Validates a single folder name: one normal path component, no traversal, no separators,
/// no leading dot, no control characters, at most [`MAX_FOLDER_NAME_LEN`] characters.
pub fn validate_folder_name(raw: &str) -> Result<String, CoreError> {
    let name = raw.trim();
    let bad = |why: &str| {
        Err(CoreError::Validation(format!(
            "Invalid session folder name '{raw}': {why}"
        )))
    };
    if name.is_empty() {
        return bad("must not be empty");
    }
    if name.chars().count() > MAX_FOLDER_NAME_LEN {
        return bad("too long (max 64 characters)");
    }
    if name.contains(['/', '\\', '\0', ':']) {
        return bad("path separators are forbidden");
    }
    if name.starts_with('.') || name.starts_with('~') {
        return bad("leading '.' or '~' is forbidden");
    }
    if name.chars().any(char::is_control) {
        return bad("control characters are forbidden");
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return bad("must be a single path component"),
    }
    if name == SESSION_FILE_NAME || name == SESSION_TEMPLATE_DEFAULTS_FILE {
        return bad("reserved name");
    }
    Ok(name.to_owned())
}

fn sanitize_opt(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(|s| sanitize_meta_text(s, MAX_TEXT_LEN, false))
        .filter(|s| !s.is_empty())
}

/// Converts a template display name into a safe `[a-z0-9_-]` slug.
pub fn session_template_slug(name: &str) -> Result<String, CoreError> {
    sanitize_style_slug(name).map_err(|_| {
        CoreError::Validation(format!(
            "Invalid session template name '{name}': use letters, digits, spaces, '-' or '_' (no path separators, leading dots, or '..')"
        ))
    })
}

fn is_default_slug(slug: &str) -> bool {
    slug == "default"
}

impl SessionTemplate {
    /// Validates and sanitizes a template from untrusted input (CLI / MCP / disk).
    pub fn validated(&self) -> Result<Self, CoreError> {
        let name = sanitize_meta_text(&self.name, 64, false);
        session_template_slug(&name)?;
        if self.version > SESSION_TEMPLATE_VERSION {
            return Err(CoreError::Validation(format!(
                "Session template version {} is newer than supported version {SESSION_TEMPLATE_VERSION}",
                self.version
            )));
        }
        let folders = SessionFolderNames {
            capture: validate_folder_name(&self.folders.capture)?,
            selects: validate_folder_name(&self.folders.selects)?,
            output: validate_folder_name(&self.folders.output)?,
            trash: validate_folder_name(&self.folders.trash)?,
        };
        if self.extra_folders.len() > MAX_EXTRA_FOLDERS {
            return Err(CoreError::Validation(format!(
                "Too many extra session folders (max {MAX_EXTRA_FOLDERS})"
            )));
        }
        let mut seen: Vec<String> = folders
            .as_array()
            .iter()
            .map(|s| s.to_lowercase())
            .collect();
        {
            let mut uniq = seen.clone();
            uniq.sort();
            uniq.dedup();
            if uniq.len() != 4 {
                return Err(CoreError::Validation(
                    "The four standard session folder names must be distinct".to_owned(),
                ));
            }
        }
        let mut extra_folders = Vec::with_capacity(self.extra_folders.len());
        for raw in &self.extra_folders {
            let f = validate_folder_name(raw)?;
            let key = f.to_lowercase();
            if seen.contains(&key) {
                return Err(CoreError::Validation(format!(
                    "Duplicate session folder name '{f}'"
                )));
            }
            seen.push(key);
            extra_folders.push(f);
        }
        if self.smart_albums.len() > MAX_ALBUMS {
            return Err(CoreError::Validation(format!(
                "Too many Smart Albums in template (max {MAX_ALBUMS})"
            )));
        }
        let mut smart_albums: Vec<SmartAlbum> = Vec::with_capacity(self.smart_albums.len());
        for a in &self.smart_albums {
            let a = a.validated()?;
            if smart_albums
                .iter()
                .any(|b| b.name.eq_ignore_ascii_case(&a.name))
            {
                continue;
            }
            smart_albums.push(a);
        }
        let default_style = sanitize_opt(&self.default_style);
        if let Some(style) = &default_style {
            // Style names follow the User Style slug rules (built-in preset ids are also slugs).
            sanitize_style_slug(style)?;
        }
        Ok(Self {
            version: SESSION_TEMPLATE_VERSION,
            name,
            description: sanitize_meta_text(&self.description, MAX_DESCRIPTION_LEN, true),
            folders,
            extra_folders,
            default_style,
            default_export_recipe: sanitize_opt(&self.default_export_recipe),
            naming_template: sanitize_opt(&self.naming_template),
            smart_albums,
            default_iptc: self.default_iptc.sanitized(),
        })
    }

    /// Filesystem-safe slug for this template's name.
    pub fn slug(&self) -> Result<String, CoreError> {
        session_template_slug(&self.name)
    }

    /// Whether this is the built-in `Default` template.
    pub fn is_builtin(&self) -> bool {
        self.slug().is_ok_and(|s| is_default_slug(&s))
    }

    /// Stamps the template's default IPTC fields onto `target`, filling only **empty** fields
    /// (existing photo metadata is never overwritten) and adding template keywords.
    /// Returns `true` if anything changed.
    pub fn stamp_iptc(&self, target: &mut IptcMeta) -> bool {
        let defaults = self.default_iptc.sanitized();
        let mut changed = false;
        for f in IPTC_FIELDS {
            let v = f.get(&defaults);
            if !v.is_empty() && f.get(target).is_empty() {
                *f.get_mut(target) = v.to_owned();
                changed = true;
            }
        }
        for k in &defaults.keywords {
            changed |= target.add_keyword(k);
        }
        changed
    }

    /// Compact JSON summary for listings.
    pub fn summary_json(&self) -> Value {
        json!({
            "name": self.name,
            "slug": self.slug().ok(),
            "builtin": self.is_builtin(),
            "description": self.description,
            "folders": self.folders,
            "extra_folders": self.extra_folders,
            "default_style": self.default_style,
            "default_export_recipe": self.default_export_recipe,
            "naming_template": self.naming_template,
            "smart_album_count": self.smart_albums.len(),
            "has_default_iptc": !self.default_iptc.is_empty(),
        })
    }
}

/// Returns the user session templates directory
/// (`$DARKRUNE_SESSION_TEMPLATES_DIR`, `$XDG_CONFIG_HOME/darkrune/session_templates`, or
/// `~/.config/darkrune/session_templates`).
pub fn default_session_templates_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DARKRUNE_SESSION_TEMPLATES_DIR_ENV)
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg)
            .join("darkrune")
            .join("session_templates");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("darkrune")
            .join("session_templates");
    }
    PathBuf::from(".darkrune-session-templates")
}

fn template_path_in_dir(dir: &Path, name_or_slug: &str) -> Result<PathBuf, CoreError> {
    let slug = session_template_slug(name_or_slug)?;
    let path = dir.join(format!("{slug}.json"));
    if path.parent() != Some(dir) {
        return Err(CoreError::Validation(format!(
            "Refusing session template path outside templates directory: '{name_or_slug}'"
        )));
    }
    Ok(path)
}

fn read_capped(path: &Path, cap: u64) -> Result<String, CoreError> {
    let md = std::fs::symlink_metadata(path)?;
    if !md.file_type().is_file() || md.len() > cap {
        return Err(CoreError::Validation(format!(
            "Refusing to read '{}' (not a regular file or larger than {cap} bytes)",
            path.display()
        )));
    }
    Ok(std::fs::read_to_string(path)?)
}

/// Saves `template` under `dir/<slug>.json`. Refuses to replace an existing template unless
/// `overwrite` is `true`, and always refuses the reserved built-in `Default` name.
pub fn save_session_template_in_dir(
    dir: &Path,
    template: &SessionTemplate,
    overwrite: bool,
) -> Result<PathBuf, CoreError> {
    let tpl = template.validated()?;
    let slug = tpl.slug()?;
    if is_default_slug(&slug) {
        return Err(CoreError::Validation(format!(
            "'{DEFAULT_TEMPLATE_NAME}' is a reserved built-in session template name"
        )));
    }
    let path = template_path_in_dir(dir, &slug)?;
    std::fs::create_dir_all(dir)?;
    if let Ok(md) = std::fs::symlink_metadata(&path) {
        if !md.file_type().is_file() {
            return Err(CoreError::Validation(format!(
                "Refusing to replace non-regular file '{}'",
                path.display()
            )));
        }
        if !overwrite {
            return Err(CoreError::Validation(format!(
                "Session template '{}' already exists (pass overwrite to replace it)",
                tpl.name
            )));
        }
    }
    let json = serde_json::to_string_pretty(&tpl)?;
    atomic_write_bytes(&path, json.as_bytes())?;
    Ok(path)
}

/// Saves `template` into the default templates directory.
pub fn save_session_template(
    template: &SessionTemplate,
    overwrite: bool,
) -> Result<PathBuf, CoreError> {
    save_session_template_in_dir(&default_session_templates_dir(), template, overwrite)
}

/// Loads a template by name or slug (`Default` resolves to the built-in template).
pub fn load_session_template_in_dir(
    dir: &Path,
    name_or_slug: &str,
) -> Result<SessionTemplate, CoreError> {
    let slug = session_template_slug(name_or_slug)?;
    if is_default_slug(&slug) {
        return Ok(builtin_default_template());
    }
    let path = template_path_in_dir(dir, &slug)?;
    if std::fs::symlink_metadata(&path).is_err() {
        return Err(CoreError::UnknownPreset(format!(
            "session template '{name_or_slug}'"
        )));
    }
    let text = read_capped(&path, MAX_TEMPLATE_BYTES)?;
    let tpl: SessionTemplate = serde_json::from_str(&text)?;
    tpl.validated()
}

/// Loads a template by name from the default templates directory.
pub fn load_session_template(name_or_slug: &str) -> Result<SessionTemplate, CoreError> {
    load_session_template_in_dir(&default_session_templates_dir(), name_or_slug)
}

/// Lists the built-in `Default` template followed by all valid user templates in `dir`
/// (sorted case-insensitively; corrupt / oversized / invalid files are skipped).
pub fn list_session_templates_in_dir(dir: &Path) -> Result<Vec<SessionTemplate>, CoreError> {
    let mut out = Vec::new();
    if dir.is_dir() {
        for entry in std::fs::read_dir(dir)? {
            if out.len() >= MAX_TEMPLATES {
                break;
            }
            let path = entry?.path();
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if fname.starts_with('.') || !fname.ends_with(".json") {
                continue;
            }
            let Ok(text) = read_capped(&path, MAX_TEMPLATE_BYTES) else {
                continue;
            };
            let Ok(tpl) = serde_json::from_str::<SessionTemplate>(&text) else {
                continue;
            };
            let Ok(tpl) = tpl.validated() else {
                continue;
            };
            if tpl.is_builtin() {
                continue;
            }
            out.push(tpl);
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    out.insert(0, builtin_default_template());
    Ok(out)
}

/// Lists templates from the default templates directory.
pub fn list_session_templates() -> Result<Vec<SessionTemplate>, CoreError> {
    list_session_templates_in_dir(&default_session_templates_dir())
}

/// Deletes a user template. Returns `Ok(false)` when it did not exist. The built-in `Default`
/// template cannot be deleted.
pub fn delete_session_template_in_dir(dir: &Path, name_or_slug: &str) -> Result<bool, CoreError> {
    let slug = session_template_slug(name_or_slug)?;
    if is_default_slug(&slug) {
        return Err(CoreError::Validation(format!(
            "The built-in '{DEFAULT_TEMPLATE_NAME}' session template cannot be deleted"
        )));
    }
    let path = template_path_in_dir(dir, &slug)?;
    match std::fs::symlink_metadata(&path) {
        Err(_) => Ok(false),
        Ok(md) if !md.file_type().is_file() => Err(CoreError::Validation(format!(
            "Refusing to delete non-regular file '{}'",
            path.display()
        ))),
        Ok(_) => {
            std::fs::remove_file(&path)?;
            Ok(true)
        }
    }
}

/// Deletes a user template from the default templates directory.
pub fn delete_session_template(name_or_slug: &str) -> Result<bool, CoreError> {
    delete_session_template_in_dir(&default_session_templates_dir(), name_or_slug)
}

/// Template defaults recorded in `<session>/.darkrune-session-template.json` at creation time, so
/// import / hot-folder ingest can auto-apply the default style and IPTC stamp.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionTemplateDefaults {
    pub version: u32,
    pub template: String,
    pub folders: SessionFolderNames,
    pub extra_folders: Vec<String>,
    pub default_style: Option<String>,
    pub default_export_recipe: Option<String>,
    pub naming_template: Option<String>,
    pub default_iptc: IptcMeta,
}

impl SessionTemplateDefaults {
    fn from_template(t: &SessionTemplate) -> Self {
        Self {
            version: SESSION_TEMPLATE_VERSION,
            template: t.name.clone(),
            folders: t.folders.clone(),
            extra_folders: t.extra_folders.clone(),
            default_style: t.default_style.clone(),
            default_export_recipe: t.default_export_recipe.clone(),
            naming_template: t.naming_template.clone(),
            default_iptc: t.default_iptc.clone(),
        }
    }

    /// Converts the recorded defaults back into a (validated) template.
    pub fn to_template(&self, name: &str) -> Result<SessionTemplate, CoreError> {
        SessionTemplate {
            version: SESSION_TEMPLATE_VERSION,
            name: name.to_owned(),
            description: String::new(),
            folders: self.folders.clone(),
            extra_folders: self.extra_folders.clone(),
            default_style: self.default_style.clone(),
            default_export_recipe: self.default_export_recipe.clone(),
            naming_template: self.naming_template.clone(),
            smart_albums: Vec::new(),
            default_iptc: self.default_iptc.clone(),
        }
        .validated()
    }

    /// Loads `<root>/.darkrune-session-template.json` (missing → `Ok(None)`).
    pub fn load(root: &Path) -> Result<Option<Self>, CoreError> {
        let path = root.join(SESSION_TEMPLATE_DEFAULTS_FILE);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(None);
        }
        let text = read_capped(&path, MAX_TEMPLATE_BYTES)?;
        let d: Self = serde_json::from_str(&text)?;
        // Re-validate everything that came from disk.
        let t = d.to_template("Session")?;
        Ok(Some(Self {
            template: sanitize_meta_text(&d.template, 64, false),
            ..Self::from_template(&t)
        }))
    }

    /// Stamps the template's default IPTC into `target` (fills only empty fields, merges
    /// keywords). Returns `true` when anything changed. See [`SessionTemplate::stamp_iptc`].
    pub fn stamp_iptc(&self, target: &mut IptcMeta) -> bool {
        let tpl = SessionTemplate {
            default_iptc: self.default_iptc.clone(),
            ..SessionTemplate::default()
        };
        tpl.stamp_iptc(target)
    }

    /// Finds the recorded template defaults for `dir` or its parent (so a hot folder pointed at
    /// `<session>/Capture` still resolves the session-level defaults).
    pub fn find_for(dir: &Path) -> Option<Self> {
        if let Ok(Some(d)) = Self::load(dir) {
            return Some(d);
        }
        dir.parent().and_then(|p| Self::load(p).ok().flatten())
    }
}

/// Result of [`create_session_from_template_at`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplateSessionReport {
    pub template: String,
    pub root: PathBuf,
    pub capture: PathBuf,
    pub selects: PathBuf,
    pub output: PathBuf,
    pub trash: PathBuf,
    pub extra_folders: Vec<PathBuf>,
    /// Folders newly created by this call.
    pub created: Vec<PathBuf>,
    /// Folders that already existed and were reused untouched.
    pub existing: Vec<PathBuf>,
    /// Smart Albums written into a new `.darkrune-session.json`.
    pub smart_albums_seeded: usize,
    /// `.darkrune-session.json` already existed and was left untouched.
    pub session_file_preserved: bool,
    /// `.darkrune-session-template.json` already existed and was left untouched.
    pub defaults_file_preserved: bool,
    pub dry_run: bool,
}

/// Validates the session root for template creation: no `..`, no NUL, not a symlink / file.
pub fn validate_session_root(root: &Path) -> Result<(), CoreError> {
    if root.as_os_str().is_empty() {
        return Err(CoreError::Validation(
            "Session root path cannot be empty".to_owned(),
        ));
    }
    if root.to_string_lossy().contains('\0') {
        return Err(CoreError::Validation(
            "Session root path must not contain NUL bytes".to_owned(),
        ));
    }
    if root.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(CoreError::Validation(
            "Session root path must not contain parent-directory traversal (`..`)".to_owned(),
        ));
    }
    if let Ok(md) = std::fs::symlink_metadata(root)
        && (md.file_type().is_symlink() || !md.is_dir())
    {
        return Err(CoreError::Validation(format!(
            "Session root must not be a symlink or existing file: {}",
            root.display()
        )));
    }
    Ok(())
}

/// Writes `bytes` to `dest` atomically **only if `dest` does not exist** (temp dotfile +
/// `sync_all` + `hard_link`). Returns `Ok(false)` if `dest` already existed.
fn atomic_write_new(dest: &Path, bytes: &[u8]) -> Result<bool, CoreError> {
    use std::io::Write as _;
    if std::fs::symlink_metadata(dest).is_ok() {
        return Ok(false);
    }
    let parent = dest
        .parent()
        .ok_or_else(|| CoreError::Validation("destination has no parent".to_owned()))?;
    let fname = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{fname}.{}.{nanos}.tmp", std::process::id()));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    let linked = std::fs::hard_link(&tmp, dest);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Creates (or completes) a session rooted at `root` from `template`.
///
/// Never overwrites anything: existing real directories are reused, symlinks or files where a
/// folder should be are rejected **before** anything is created, and the session files are only
/// written when absent. With `dry_run`, nothing is touched and the planned layout is returned.
pub fn create_session_from_template_at(
    root: &Path,
    template: &SessionTemplate,
    dry_run: bool,
) -> Result<TemplateSessionReport, CoreError> {
    let tpl = template.validated()?;
    validate_session_root(root)?;
    let f = &tpl.folders;
    let std_dirs = [
        root.join(&f.capture),
        root.join(&f.selects),
        root.join(&f.output),
        root.join(&f.trash),
    ];
    let extra: Vec<PathBuf> = tpl.extra_folders.iter().map(|e| root.join(e)).collect();

    // Pre-flight: refuse any symlink / non-directory in place of a session folder.
    let mut existing = Vec::new();
    let mut to_create = Vec::new();
    for dir in std::iter::once(&root.to_path_buf())
        .chain(std_dirs.iter())
        .chain(extra.iter())
    {
        match std::fs::symlink_metadata(dir) {
            Ok(md) if md.file_type().is_symlink() || !md.is_dir() => {
                return Err(CoreError::Validation(format!(
                    "Session folder cannot be a symlink or existing file: {}",
                    dir.display()
                )));
            }
            Ok(_) => existing.push(dir.clone()),
            Err(_) => to_create.push(dir.clone()),
        }
    }
    let session_file = root.join(SESSION_FILE_NAME);
    let defaults_file = root.join(SESSION_TEMPLATE_DEFAULTS_FILE);
    let session_file_preserved = std::fs::symlink_metadata(&session_file).is_ok();
    let defaults_file_preserved = std::fs::symlink_metadata(&defaults_file).is_ok();

    let mut report = TemplateSessionReport {
        template: tpl.name.clone(),
        root: root.to_path_buf(),
        capture: std_dirs[0].clone(),
        selects: std_dirs[1].clone(),
        output: std_dirs[2].clone(),
        trash: std_dirs[3].clone(),
        extra_folders: extra.clone(),
        created: to_create.clone(),
        existing,
        smart_albums_seeded: if session_file_preserved {
            0
        } else {
            tpl.smart_albums.len()
        },
        session_file_preserved,
        defaults_file_preserved,
        dry_run,
    };
    if dry_run {
        return Ok(report);
    }

    for dir in &to_create {
        match std::fs::create_dir(dir) {
            Ok(()) => {}
            // Raced into existence: accept only a real directory.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let md = std::fs::symlink_metadata(dir)?;
                if md.file_type().is_symlink() || !md.is_dir() {
                    return Err(CoreError::Validation(format!(
                        "Session folder cannot be a symlink or existing file: {}",
                        dir.display()
                    )));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }

    if !session_file_preserved && !tpl.smart_albums.is_empty() {
        let settings = SessionSettings {
            version: 1,
            smart_albums: tpl.smart_albums.clone(),
        };
        let json = serde_json::to_string_pretty(&settings)?;
        if !atomic_write_new(&session_file, json.as_bytes())? {
            report.session_file_preserved = true;
            report.smart_albums_seeded = 0;
        }
    } else if !session_file_preserved {
        report.smart_albums_seeded = 0;
    }

    if !defaults_file_preserved && !tpl.is_builtin() {
        let defaults = SessionTemplateDefaults::from_template(&tpl);
        let json = serde_json::to_string_pretty(&defaults)?;
        if !atomic_write_new(&defaults_file, json.as_bytes())? {
            report.defaults_file_preserved = true;
        }
    }
    Ok(report)
}

/// Creates a new session `parent/session_name` from `template` (`session_name` must be a single
/// safe path component).
pub fn create_session_from_template(
    parent: &Path,
    session_name: &str,
    template: &SessionTemplate,
) -> Result<TemplateSessionReport, CoreError> {
    let name = validate_folder_name(session_name)?;
    create_session_from_template_at(&parent.join(name), template, false)
}

/// Captures the structure and settings of an existing session folder as a named template:
/// folder names / defaults from `.darkrune-session-template.json` when present (else the standard
/// four folders), extra real subfolders (up to [`MAX_EXTRA_FOLDERS`], hidden and unsafe names
/// skipped), and Smart Albums from `.darkrune-session.json`.
pub fn save_template_from_session(folder: &Path, name: &str) -> Result<SessionTemplate, CoreError> {
    let md = std::fs::symlink_metadata(folder).map_err(|e| {
        CoreError::Validation(format!(
            "Session folder unavailable '{}': {e}",
            folder.display()
        ))
    })?;
    if md.file_type().is_symlink() || !md.is_dir() {
        return Err(CoreError::Validation(format!(
            "Session folder must be a real directory: {}",
            folder.display()
        )));
    }
    let mut tpl = match SessionTemplateDefaults::load(folder)? {
        Some(d) => d.to_template(name)?,
        None => SessionTemplate {
            name: name.to_owned(),
            description: String::new(),
            ..SessionTemplate::default()
        },
    };
    tpl.name = name.to_owned();
    tpl.description = format!("Saved from session '{}'", folder.display());

    let std_names: Vec<String> = tpl
        .folders
        .as_array()
        .iter()
        .map(|s| s.to_lowercase())
        .collect();
    let mut extras: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let Some(n) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Ok(n) = validate_folder_name(&n) else {
            continue;
        };
        if std_names.contains(&n.to_lowercase()) {
            continue;
        }
        extras.push(n);
    }
    extras.sort_by_key(|s| s.to_lowercase());
    for e in tpl.extra_folders.drain(..) {
        if !extras.iter().any(|x| x.eq_ignore_ascii_case(&e)) {
            extras.push(e);
        }
    }
    extras.truncate(MAX_EXTRA_FOLDERS);
    tpl.extra_folders = extras;
    tpl.smart_albums = SessionSettings::load(folder)?.smart_albums;
    tpl.validated()
}

/// JSON schema describing a session template (for `dr schema` / MCP discovery).
pub fn session_template_schema_json() -> Value {
    json!({
        "type": "object",
        "properties": {
            "version": { "type": "integer", "const": SESSION_TEMPLATE_VERSION },
            "name": { "type": "string", "maxLength": 64 },
            "description": { "type": "string" },
            "folders": {
                "type": "object",
                "properties": {
                    "capture": { "type": "string", "default": "Capture" },
                    "selects": { "type": "string", "default": "Selects" },
                    "output": { "type": "string", "default": "Output" },
                    "trash": { "type": "string", "default": "Trash" }
                }
            },
            "extra_folders": { "type": "array", "items": { "type": "string" }, "maxItems": MAX_EXTRA_FOLDERS },
            "default_style": { "type": ["string", "null"] },
            "default_export_recipe": { "type": ["string", "null"] },
            "naming_template": { "type": ["string", "null"] },
            "smart_albums": { "type": "array", "maxItems": MAX_ALBUMS },
            "default_iptc": { "type": "object", "description": "IPTC fields (creator, copyright, credit, usage_terms, keywords, …) stamped on import when empty." }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::albums::{AlbumRule, MatchMode};

    fn tmp(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("rune_tpl_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn sample() -> SessionTemplate {
        SessionTemplate {
            name: "Wedding Day".into(),
            description: "Wedding layout".into(),
            folders: SessionFolderNames {
                capture: "Ingest".into(),
                ..SessionFolderNames::default()
            },
            extra_folders: vec!["Client Proofs".into(), "Raw Backup".into()],
            default_style: Some("warm-film".into()),
            default_export_recipe: Some("Web 2048".into()),
            naming_template: Some("{name}_{counter:4}".into()),
            smart_albums: vec![SmartAlbum {
                name: "Keepers".into(),
                match_mode: MatchMode::All,
                rules: vec![AlbumRule::MinRating(3)],
            }],
            default_iptc: IptcMeta {
                creator: "Jane Doe".into(),
                copyright: "© 2026 Jane Doe".into(),
                ..IptcMeta::default()
            },
            ..SessionTemplate::default()
        }
    }

    #[test]
    fn template_round_trip_save_load_list_delete() {
        let dir = tmp("rt");
        let t = sample();
        let path = save_session_template_in_dir(&dir, &t, false).unwrap();
        assert!(path.ends_with("wedding_day.json"));
        let loaded = load_session_template_in_dir(&dir, "Wedding Day").unwrap();
        assert_eq!(loaded, t.validated().unwrap());
        // No-clobber by default.
        assert!(save_session_template_in_dir(&dir, &t, false).is_err());
        assert!(save_session_template_in_dir(&dir, &t, true).is_ok());
        let list = list_session_templates_in_dir(&dir).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[0].is_builtin());
        assert_eq!(list[1].name, "Wedding Day");
        assert!(delete_session_template_in_dir(&dir, "wedding_day").unwrap());
        assert!(!delete_session_template_in_dir(&dir, "wedding_day").unwrap());
        assert!(delete_session_template_in_dir(&dir, "Default").is_err());
        assert!(save_session_template_in_dir(&dir, &builtin_default_template(), true).is_err());
        assert!(
            load_session_template_in_dir(&dir, "default")
                .unwrap()
                .is_builtin()
        );
        // Missing/unknown fields tolerated via serde(default).
        let partial: SessionTemplate = serde_json::from_str(r#"{"name":"Mini"}"#).unwrap();
        let v = partial.validated().unwrap();
        assert_eq!(v.folders, SessionFolderNames::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_names_and_folders_are_rejected() {
        for bad in [
            "", "..", "../x", "a/b", "a\\b", ".hidden", "~home", "a\0b", "C:", "x\ny",
        ] {
            assert!(validate_folder_name(bad).is_err(), "folder {bad:?}");
        }
        assert!(validate_folder_name(".darkrune-session.json").is_err());
        for bad in ["", "../evil", "a/b", ".x", "!!!"] {
            assert!(session_template_slug(bad).is_err(), "name {bad:?}");
        }
        let mut t = sample();
        t.extra_folders = vec!["../escape".into()];
        assert!(t.validated().is_err());
        let mut t = sample();
        t.extra_folders = (0..17).map(|i| format!("F{i}")).collect();
        assert!(t.validated().is_err());
        let mut t = sample();
        t.extra_folders = vec!["selects".into()];
        assert!(t.validated().is_err(), "duplicate of standard folder");
        let mut t = sample();
        t.folders.trash = "Ingest".into();
        assert!(t.validated().is_err(), "standard names must be distinct");
        let mut t = sample();
        t.default_style = Some("../../etc/passwd".into());
        assert!(t.validated().is_err());
        let dir = tmp("bad");
        assert!(load_session_template_in_dir(&dir, "../../etc/passwd").is_err());
        assert!(delete_session_template_in_dir(&dir, "../x").is_err());
        assert!(validate_session_root(Path::new("/tmp/../escape")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_from_template_no_clobber_and_seeds_albums() {
        let parent = tmp("create");
        let t = sample();
        let rep = create_session_from_template(&parent, "Smith 2026", &t).unwrap();
        let root = parent.join("Smith 2026");
        for d in [
            "Ingest",
            "Selects",
            "Output",
            "Trash",
            "Client Proofs",
            "Raw Backup",
        ] {
            assert!(root.join(d).is_dir(), "{d}");
        }
        assert_eq!(rep.smart_albums_seeded, 1);
        let settings = SessionSettings::load(&root).unwrap();
        assert_eq!(settings.smart_albums.len(), 1);
        assert_eq!(settings.smart_albums[0].name, "Keepers");
        let defaults = SessionTemplateDefaults::find_for(&root.join("Ingest")).unwrap();
        assert_eq!(defaults.default_style.as_deref(), Some("warm-film"));
        assert_eq!(defaults.template, "Wedding Day");

        // Existing files are never overwritten; re-running preserves them.
        let user_file = root.join("Selects").join("keep.txt");
        std::fs::write(&user_file, b"mine").unwrap();
        std::fs::write(root.join(SESSION_FILE_NAME), b"{\"version\":1}").unwrap();
        let rep2 = create_session_from_template_at(&root, &t, false).unwrap();
        assert!(rep2.session_file_preserved && rep2.defaults_file_preserved);
        assert_eq!(rep2.smart_albums_seeded, 0);
        assert!(rep2.created.is_empty());
        assert_eq!(std::fs::read(&user_file).unwrap(), b"mine");
        assert_eq!(
            std::fs::read(root.join(SESSION_FILE_NAME)).unwrap(),
            b"{\"version\":1}"
        );

        // A file where a folder should be is rejected before anything is created.
        let root3 = parent.join("blocked");
        std::fs::create_dir(&root3).unwrap();
        std::fs::write(root3.join("Trash"), b"x").unwrap();
        assert!(create_session_from_template_at(&root3, &t, false).is_err());
        assert!(!root3.join("Ingest").exists());
        #[cfg(unix)]
        {
            let root4 = parent.join("linked");
            std::fs::create_dir(&root4).unwrap();
            std::os::unix::fs::symlink(&parent, root4.join("Output")).unwrap();
            assert!(create_session_from_template_at(&root4, &t, false).is_err());
        }
        assert!(create_session_from_template(&parent, "../evil", &t).is_err());

        // Dry run touches nothing.
        let dry = parent.join("dry");
        let rep = create_session_from_template_at(&dry, &t, true).unwrap();
        assert!(rep.dry_run && !dry.exists());

        // Built-in Default matches `session init` and writes no session files.
        let def = parent.join("def");
        create_session_from_template_at(&def, &builtin_default_template(), false).unwrap();
        for d in ["Capture", "Selects", "Output", "Trash"] {
            assert!(def.join(d).is_dir());
        }
        assert!(!def.join(SESSION_FILE_NAME).exists());
        assert!(!def.join(SESSION_TEMPLATE_DEFAULTS_FILE).exists());
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn save_template_from_existing_session_captures_structure() {
        let parent = tmp("fromsess");
        let t = sample();
        create_session_from_template(&parent, "S1", &t).unwrap();
        let root = parent.join("S1");
        std::fs::create_dir(root.join("Retouch")).unwrap();
        std::fs::create_dir(root.join(".cache")).unwrap();
        let captured = save_template_from_session(&root, "Copied").unwrap();
        assert_eq!(captured.name, "Copied");
        assert_eq!(captured.folders.capture, "Ingest");
        assert!(captured.extra_folders.contains(&"Retouch".to_owned()));
        assert!(captured.extra_folders.contains(&"Client Proofs".to_owned()));
        assert!(!captured.extra_folders.iter().any(|e| e.starts_with('.')));
        assert_eq!(captured.smart_albums.len(), 1);
        assert_eq!(captured.default_style.as_deref(), Some("warm-film"));
        assert_eq!(captured.default_iptc.creator, "Jane Doe");
        assert!(save_template_from_session(&root.join("missing"), "X").is_err());
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn stamp_iptc_fills_only_empty_fields() {
        let t = sample();
        let mut m = IptcMeta {
            creator: "Existing".into(),
            ..IptcMeta::default()
        };
        assert!(t.stamp_iptc(&mut m));
        assert_eq!(m.creator, "Existing");
        assert_eq!(m.copyright, "© 2026 Jane Doe");
        assert!(!t.stamp_iptc(&mut m));
    }
}
