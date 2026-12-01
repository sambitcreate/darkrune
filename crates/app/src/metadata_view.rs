//! Capture One-style Metadata inspector tab: IPTC fields, hierarchical keywords,
//! Copy / Paste Metadata to the filtered selection, and opt-in `.xmp` sidecar sync.
//!
//! The editor buffers text edits in [`MetadataEditor`] and commits them through the same
//! core `MetaPatch` / `apply_meta_patch` path used by `dr meta` and MCP `darkrune_metadata`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use darkrune_core::{
    EditActor, IPTC_FIELDS, IptcMeta, MetaCopyOptions, MetaPatch, MetaWriteOptions, PhotoMeta,
    ToolCardId, apply_meta_patch, apply_meta_patch_to_file, copy_patch_from,
};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text, text_input};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip};
use crate::tokens::{self, border, space, ty, with_disabled_cursor};
use crate::ui::lighting::MARK_FLAT;
use crate::ui::{
    StudioButton, StudioButtonVariant, StudioIconButton, StudioSwitch, studio_text_field_compact,
};

/// Buffered GUI metadata editor state (one `TextEdit` per registered IPTC field).
pub struct MetadataEditor {
    /// Photo whose metadata is loaded into the buffers.
    pub for_path: Option<PathBuf>,
    pub fields: Vec<TextEdit>,
    pub keyword_edit: TextEdit,
    pub keywords: Vec<String>,
    /// Metadata clipboard for Copy / Paste Metadata.
    pub clipboard: Option<IptcMeta>,
    /// Also write `<stem>.xmp` sidecars when applying.
    pub write_xmp: bool,
    pub status: Option<String>,
    /// Batch Rename template.
    pub rename_edit: TextEdit,
    /// Cached Batch Rename preview lines (refreshed on template edits / photo switches).
    pub rename_preview: Vec<String>,
    /// The metadata the buffers were loaded from: only fields typed away from it are written,
    /// so an apply / auto-save never reverts fields an agent or `dr meta` changed meanwhile.
    pub baseline: IptcMeta,
}

impl Default for MetadataEditor {
    fn default() -> Self {
        Self {
            for_path: None,
            fields: IPTC_FIELDS.iter().map(|_| TextEdit::new("")).collect(),
            keyword_edit: TextEdit::new(""),
            keywords: Vec::new(),
            clipboard: None,
            write_xmp: false,
            status: None,
            rename_edit: TextEdit::new("{ImageName}_{Counter}"),
            rename_preview: Vec::new(),
            baseline: IptcMeta::default(),
        }
    }
}

impl MetadataEditor {
    pub fn any_focused(&self) -> bool {
        self.keyword_edit.focused
            || self.rename_edit.focused
            || self.fields.iter().any(|f| f.focused)
    }

    pub fn blur_all(&mut self) -> bool {
        let had = self.any_focused();
        self.keyword_edit.focused = false;
        self.rename_edit.focused = false;
        for f in &mut self.fields {
            f.focused = false;
        }
        had
    }

    pub fn load(&mut self, path: Option<PathBuf>, iptc: &IptcMeta) {
        self.for_path = path;
        for (edit, spec) in self.fields.iter_mut().zip(IPTC_FIELDS) {
            *edit = TextEdit::new(spec.get(iptc));
        }
        self.keyword_edit = TextEdit::new("");
        self.keywords = iptc.keywords.clone();
        self.status = None;
        self.baseline = iptc.clone().sanitized();
    }

    /// Current buffered state as a sanitized `IptcMeta`.
    pub fn to_iptc(&self) -> IptcMeta {
        let mut m = IptcMeta::default();
        for (edit, spec) in self.fields.iter().zip(IPTC_FIELDS) {
            *spec.get_mut(&mut m) = edit.text.clone();
        }
        m.keywords = self.keywords.clone();
        m.sanitized()
    }

    pub fn is_dirty(&self, saved: &IptcMeta) -> bool {
        &self.to_iptc() != saved
    }
}

fn active_iptc(s: &AppState) -> IptcMeta {
    s.catalog
        .active_meta()
        .map(|m| m.iptc.clone())
        .unwrap_or_default()
}

/// Reloads the editor buffers from the active catalog entry (call on every photo switch).
pub fn on_photo_switch(s: &mut AppState) {
    let path = s.catalog.active_path().map(Path::to_path_buf);
    autosave_outgoing_buffers(s, path.as_deref());
    let iptc = active_iptc(s);
    s.meta_editor.load(path, &iptc);
    if s.albums.loaded_for != s.catalog.folder {
        s.albums.facets = None;
        crate::albums_view::reload_albums(s);
    }
}

/// Loads the editor for the active photo when the Meta tab opens, unless it already holds
/// that photo's (possibly unsaved) buffers.
pub fn on_tab_opened(s: &mut AppState) {
    if s.meta_editor.for_path.is_none()
        || s.meta_editor.for_path.as_deref() != s.catalog.active_path()
    {
        on_photo_switch(s);
    }
}

/// Syncs metadata written to disk by MCP / CLI into matching catalog entries (and the editor
/// buffers when they hold no unsaved edits). Returns `true` if anything changed.
pub fn reload_entry_metadata(s: &mut AppState, path: &Path, disk: &PhotoMeta) -> bool {
    let resolved = catalog_path_for(s, path);
    let path = resolved.as_deref().unwrap_or(path);
    let editor_clean = s.meta_editor.for_path.as_deref() == Some(path)
        && !s.meta_editor.any_focused()
        && s.catalog
            .entries
            .iter()
            .find(|e| e.path == path)
            .is_none_or(|e| !s.meta_editor.is_dirty(&e.meta.iptc));
    let mut changed = false;
    for entry in s.catalog.entries.iter_mut().filter(|e| e.path == path) {
        entry.meta.iptc = disk.iptc.clone();
        entry.meta.revision = disk.revision;
        entry.meta.history = disk.history.clone();
        changed = true;
    }
    if editor_clean {
        s.meta_editor.load(Some(path.to_path_buf()), &disk.iptc);
    }
    changed
}

/// Metadata-only update of `path`'s sidecar through the same core path as `dr meta` / MCP
/// `darkrune_metadata`: the patch is applied to the ON-DISK sidecar (recipe, revision, history and
/// variants preserved), then only `iptc` / `revision` / `history` are merged back into matching
/// catalog entries, so a dirty, unsaved develop recipe is never persisted as a side effect.
fn write_meta_patch(s: &mut AppState, path: &Path, patch: &MetaPatch) -> Result<bool, String> {
    if s.demo_mode {
        let Some(entry) = s.catalog.entries.iter_mut().find(|e| e.path == path) else {
            return Ok(false);
        };
        let diffs = apply_meta_patch(&mut entry.meta, patch, EditActor::Human)
            .map_err(|e| e.to_string())?;
        return Ok(!diffs.is_empty());
    }
    let res = apply_meta_patch_to_file(
        path,
        patch,
        EditActor::Human,
        MetaWriteOptions {
            dry_run: false,
            write_xmp: s.meta_editor.write_xmp,
            xmp_overwrite_foreign: false,
        },
    )
    .map_err(|e| e.to_string())?;
    for entry in s.catalog.entries.iter_mut().filter(|e| e.path == path) {
        entry.meta.iptc = res.meta.iptc.clone();
        entry.meta.revision = res.meta.revision;
        entry.meta.history = res.meta.history.clone();
    }
    Ok(!res.diffs.is_empty())
}

fn patch_entry(s: &mut AppState, idx: usize, patch: &MetaPatch) -> Result<bool, String> {
    let Some(path) = s.catalog.entries.get(idx).map(|e| e.path.clone()) else {
        return Ok(false);
    };
    write_meta_patch(s, &path, patch)
}

/// Patch for the fields the user typed away from the loaded baseline (an emptied field clears,
/// edited keywords replace). `None` when nothing was typed.
fn editor_patch(s: &AppState) -> Result<Option<MetaPatch>, String> {
    let ed = &s.meta_editor;
    let now = ed.to_iptc();
    let fields: Vec<String> = IPTC_FIELDS
        .iter()
        .filter(|f| f.get(&now) != f.get(&ed.baseline))
        .map(|f| f.id.to_owned())
        .collect();
    let keywords = now.keywords != ed.baseline.keywords;
    if fields.is_empty() && !keywords {
        return Ok(None);
    }
    copy_patch_from(
        &now,
        &MetaCopyOptions {
            fields: Some(fields),
            keywords,
            merge_keywords: false,
            skip_empty: false,
        },
    )
    .map(Some)
    .map_err(|e| e.to_string())
}

/// Auto-applies typed-but-unapplied buffers to the photo they were loaded for before the editor
/// switches to `incoming` (ENGINEERING_GUIDELINES §3: switching photos never silently drops
/// edits). Returns `true` when buffers were written.
fn autosave_outgoing_buffers(s: &mut AppState, incoming: Option<&Path>) -> bool {
    let Some(outgoing) = s.meta_editor.for_path.clone() else {
        return false;
    };
    if Some(outgoing.as_path()) == incoming {
        return false;
    }
    if !s.catalog.entries.iter().any(|e| e.path == outgoing) {
        return false;
    }
    let result = match editor_patch(s) {
        Ok(None) => return false,
        Ok(Some(patch)) => write_meta_patch(s, &outgoing, &patch),
        Err(e) => Err(e),
    };
    let name = outgoing
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match result {
        Ok(written) => {
            if written {
                s.status_message = Some(format!("Metadata auto-saved for {name}"));
            }
            written
        }
        Err(e) => {
            s.status_message = Some(format!("Metadata auto-save failed for {name}: {e}"));
            false
        }
    }
}

/// Commits the buffered editor fields to the active photo's sidecar.
pub fn apply_editor_tx(s: &mut AppState, tx: &mut Tx) {
    let Some(idx) = s.catalog.active_index else {
        return;
    };
    if s.meta_editor.for_path.as_deref() != s.catalog.active_path() {
        // Buffers were never loaded or belong to another photo: load instead of writing, so
        // stale / empty buffers can never clear the active photo's metadata.
        on_photo_switch(s);
        return;
    }
    let result = match editor_patch(s) {
        Ok(None) => Ok(false),
        Ok(Some(patch)) => patch_entry(s, idx, &patch),
        Err(e) => {
            s.meta_editor.status = Some(e);
            return;
        }
    };
    s.meta_editor.status = Some(match result {
        Ok(true) => "Metadata saved".to_owned(),
        Ok(false) => "No metadata changes".to_owned(),
        Err(e) => format!("Metadata save failed: {e}"),
    });
    let iptc = active_iptc(s);
    let path = s.meta_editor.for_path.clone();
    let status = s.meta_editor.status.take();
    s.meta_editor.load(path, &iptc);
    s.meta_editor.status = status;
    s.sync_window_state(tx);
}

pub fn add_keyword_from_edit(s: &mut AppState) {
    let raw = s.meta_editor.keyword_edit.text.clone();
    let mut m = IptcMeta {
        keywords: s.meta_editor.keywords.clone(),
        ..IptcMeta::default()
    };
    for part in raw.split(',') {
        m.add_keyword(part);
    }
    s.meta_editor.keywords = m.keywords;
    s.meta_editor.keyword_edit.clear();
}

/// Copies the active photo's saved metadata into the metadata clipboard.
pub fn copy_metadata(s: &mut AppState) {
    s.meta_editor.clipboard = Some(active_iptc(s));
    s.meta_editor.status = Some("Metadata copied".to_owned());
}

/// Pastes the clipboard (non-empty fields, merged keywords) onto every photo in the current
/// filtered view — Capture One "Copy metadata to selection".
pub fn paste_metadata_to_filtered_tx(s: &mut AppState, tx: &mut Tx) {
    let Some(clip) = s.meta_editor.clipboard.clone() else {
        return;
    };
    let patch = match copy_patch_from(
        &clip,
        &MetaCopyOptions {
            fields: None,
            keywords: true,
            merge_keywords: true,
            skip_empty: true,
        },
    ) {
        Ok(p) => p,
        Err(e) => {
            s.meta_editor.status = Some(e.to_string());
            return;
        }
    };
    let mut changed = 0usize;
    let mut failed = 0usize;
    for idx in s.catalog.filtered_indices() {
        match patch_entry(s, idx, &patch) {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(_) => failed += 1,
        }
    }
    on_photo_switch(s);
    s.meta_editor.status = Some(if failed == 0 {
        format!("Pasted metadata onto {changed} photo(s)")
    } else {
        format!("Pasted onto {changed} photo(s), {failed} failed")
    });
    s.sync_window_state(tx);
}

fn field_row(s: &AppState, k: &Kit, idx: usize) -> El {
    let theme = tokens::active_theme();
    let spec = &IPTC_FIELDS[idx];
    col()
        .key(format!("meta-field-{}", spec.id))
        .w_full()
        .gap(space::XXS)
        .child(text(spec.label).font(ty::caption(k)).color(theme.ink_muted))
        .child(
            studio_text_field_compact(theme, format!("meta-field-box-{}", spec.id)).child(
                text_input(&s.meta_editor.fields[idx], ty::control_label(k))
                    .key(format!("meta-field-input-{}", spec.id))
                    .role("textbox")
                    .label(spec.label)
                    .single_line()
                    .truncate_fade()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .color(theme.ink)
                    .placeholder(spec.label, theme.ink_faint)
                    .caret(theme.ink, theme.accent_ring)
                    .on_edit(move |s: &mut AppState| &mut s.meta_editor.fields[idx])
                    .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx| match ev.key {
                        Key::Enter => {
                            apply_editor_tx(s, tx);
                            true
                        }
                        _ => false,
                    }),
            ),
        )
}

fn keyword_chip(k: &Kit, idx: usize, kw: &str) -> El {
    let theme = tokens::active_theme();
    let depth = kw.matches('|').count();
    let leaf = kw.rsplit('|').next().unwrap_or(kw).to_owned();
    let parent = kw.rsplit_once('|').map(|(p, _)| p.replace('|', " › "));
    row()
        .key(format!("meta-kw-{idx}"))
        .w_full()
        .min_h(28.0)
        .items_center()
        .justify_between()
        .gap(space::XS)
        .px(space::MD)
        .py(space::XXS)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.divider)
        .mark(MARK_FLAT)
        .child(
            row()
                .min_w(0.0)
                .shrink()
                .gap(space::XS)
                .items_center()
                .child(
                    text(leaf)
                        .font(ty::control_label(k))
                        .color(theme.ink)
                        .truncate_fade(),
                )
                .child(
                    text(parent.unwrap_or_else(|| {
                        if depth == 0 {
                            String::new()
                        } else {
                            kw.to_owned()
                        }
                    }))
                    .font(ty::caption(k))
                    .color(theme.ink_faint)
                    .truncate_fade(),
                ),
        )
        .child(
            StudioIconButton::new(&icons::CLOSE, format!("Remove keyword {kw}"))
                .variant(StudioButtonVariant::Ghost)
                .size_pt(22.0, 11.0)
                .on_press(move |s: &mut AppState| {
                    if idx < s.meta_editor.keywords.len() {
                        s.meta_editor.keywords.remove(idx);
                    }
                })
                .build(theme),
        )
}

/// Re-points catalog entries, thumbnails, and the open image after on-disk renames.
pub fn apply_renames(s: &mut AppState, renamed: &[(PathBuf, PathBuf)]) -> bool {
    let mut changed = false;
    for (from, to) in renamed {
        // MCP / CLI callers pass agent-spelled paths; follow the catalog's spelling so the
        // entry is found (and renamed under the same directory spelling).
        let (from, to) = match catalog_path_for(s, from) {
            Some(cat) if &cat != from => {
                let to = match (cat.parent(), to.file_name()) {
                    (Some(dir), Some(name)) => dir.join(name),
                    _ => to.clone(),
                };
                (cat, to)
            }
            _ => (from.clone(), to.clone()),
        };
        let (from, to) = (&from, &to);
        for entry in s.catalog.entries.iter_mut().filter(|e| &e.path == from) {
            entry.path = to.clone();
            changed = true;
        }
        s.rename_thumbnail_key(from, to);
        s.evict_prefetch_path(from);
        if s.image.source_path.as_deref() == Some(from.as_path()) {
            let mut img = (*s.image).clone();
            img.source_path = Some(to.clone());
            if let Some(name) = to.file_name() {
                img.display_name = name.to_string_lossy().into_owned();
            }
            s.image = Arc::new(img);
            changed = true;
        }
        if s.meta_editor.for_path.as_deref() == Some(from.as_path()) {
            s.meta_editor.for_path = Some(to.clone());
        }
        // Group Similar stacks and the Smart Adjustments reference key on catalog paths: a
        // renamed stack representative would otherwise hide the rest of its stack.
        let mut stacks_changed = false;
        for p in s.similar.stacks.iter_mut().flatten() {
            if p == from {
                *p = to.clone();
                changed = true;
                stacks_changed = true;
            }
        }
        if stacks_changed {
            s.similar.rebuild_index();
        }
        if let Some(r) = s.smart.reference.as_mut()
            && r.path.as_deref() == Some(from.as_path())
        {
            r.path = Some(to.clone());
        }
    }
    changed
}

/// Canonical spelling of `p` that also works for files that no longer exist (renamed away):
/// canonicalizes the parent directory and re-appends the file name.
fn canonical_lossy(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = std::fs::canonicalize(p) {
        return Some(c);
    }
    let name = p.file_name()?;
    let parent = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    std::fs::canonicalize(parent).ok().map(|d| d.join(name))
}

/// Resolves an externally supplied (agent / CLI) photo path to the matching catalog entry's
/// path, tolerating symlinked parents (`/var` vs `/private/var`) and relative spellings.
fn catalog_path_for(s: &AppState, p: &Path) -> Option<PathBuf> {
    if let Some(e) = s.catalog.entries.iter().find(|e| e.path == p) {
        return Some(e.path.clone());
    }
    let target = canonical_lossy(p)?;
    let name = p.file_name()?;
    s.catalog
        .entries
        .iter()
        .filter(|e| e.path.file_name() == Some(name))
        .find(|e| canonical_lossy(&e.path).as_deref() == Some(target.as_path()))
        .map(|e| e.path.clone())
}

fn filtered_paths(s: &AppState) -> Vec<PathBuf> {
    s.catalog
        .filtered_indices()
        .into_iter()
        .filter_map(|i| s.catalog.entries.get(i).map(|e| e.path.clone()))
        .collect()
}

/// Renames every photo in the filtered view using the Batch Rename template.
pub fn batch_rename_filtered_tx(s: &mut AppState, tx: &mut Tx) {
    use darkrune_decode::rename::{apply_batch_rename, plan_batch_rename};
    if s.demo_mode {
        s.meta_editor.status = Some("Batch Rename is unavailable for the demo session".to_owned());
        return;
    }
    let paths = filtered_paths(s);
    let template = s.meta_editor.rename_edit.text.clone();
    let result = plan_batch_rename(&paths, &template, 1).and_then(|plan| {
        let n = apply_batch_rename(&plan)?;
        Ok((plan, n))
    });
    match result {
        Ok((plan, n)) => {
            let pairs: Vec<(PathBuf, PathBuf)> = plan
                .iter()
                .flat_map(|g| g.moves.iter())
                .filter(|m| m.kind == "photo" && m.from != m.to)
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect();
            apply_renames(s, &pairs);
            refresh_rename_preview(s);
            s.meta_editor.status = Some(format!("Renamed {n} photo group(s)"));
        }
        Err(e) => s.meta_editor.status = Some(format!("Rename aborted: {e}")),
    }
    s.sync_window_state(tx);
}

/// Recomputes the cached Batch Rename preview (first 3 filtered photos).
pub fn refresh_rename_preview(s: &mut AppState) {
    if s.demo_mode {
        s.meta_editor.rename_preview.clear();
        return;
    }
    let paths = filtered_paths(s);
    s.meta_editor.rename_preview = match darkrune_decode::rename::plan_batch_rename(
        &paths[..paths.len().min(3)],
        &s.meta_editor.rename_edit.text,
        1,
    ) {
        Ok(plan) => plan
            .iter()
            .map(|g| format!("{} → {}", g.old_stem, g.new_stem))
            .collect(),
        Err(e) => vec![format!("⚠ {e}")],
    };
}

pub(crate) fn rename_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let count = s.catalog.filtered_indices().len();
    let template_modified = s.meta_editor.rename_edit.text.trim() != "{ImageName}_{Counter}";
    let mut card = col()
        .key("meta-rename")
        .w_full()
        .gap(space::SM)
        .child(
            studio_text_field_compact(theme, "meta-rename-field").child(
                text_input(&s.meta_editor.rename_edit, ty::control_label(k))
                    .key("meta-rename-input")
                    .role("textbox")
                    .label("Batch rename template")
                    .single_line()
                    .truncate_fade()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .color(theme.ink)
                    .placeholder("{ImageName}_{Counter}", theme.ink_faint)
                    .caret(theme.ink, theme.accent_ring)
                    .on_edit(|s: &mut AppState| &mut s.meta_editor.rename_edit)
                    .on_input_change(|s: &mut AppState, _tx| refresh_rename_preview(s)),
            ),
        )
        .child(
            text("Tokens: {Counter} {Date} {Camera} {Title} {Creator} {City} {Keyword} {Rating}")
                .font(ty::caption(k))
                .color(theme.ink_faint)
                .wrap(),
        );
    for line in &s.meta_editor.rename_preview {
        card = card.child(
            text(line.as_str())
                .font(ty::code_inline(k))
                .color(theme.ink_muted)
                .truncate_fade(),
        );
    }
    let rename_disabled = s.demo_mode || count == 0;
    let body = card.child(with_disabled_cursor(
        StudioButton::new(format!("Rename {count} photo(s)"))
            .variant(StudioButtonVariant::Secondary)
            .compact(true)
            .disabled(rename_disabled)
            .on_press_tx(batch_rename_filtered_tx)
            .build(theme),
        rename_disabled,
    ));
    crate::widgets::collapsible_section_card(
        k,
        "card-batch-rename",
        "Batch Rename",
        s.batch_rename_open,
        template_modified,
        |s| s.toggle_tool_card_open(ToolCardId::BatchRename),
        s.hovered_info,
        InfoTip {
            title: "Batch Rename",
            shortcut: None,
            description: "Rename filtered session photos and companion sidecars safely using token templates with live preview.",
            cli_key: "dr rename --template '{ImageName}_{Counter}'",
            tier: "Tier 1 · Info",
        },
        None,
        body,
    )
}

/// IPTC Metadata & Keywords card.
pub(crate) fn iptc_metadata_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let saved = active_iptc(s);
    let dirty = s.meta_editor.is_dirty(&saved);
    let has_photo = s.catalog.active_index.is_some();
    let has_content = dirty
        || !s.meta_editor.keywords.is_empty()
        || s.meta_editor
            .fields
            .iter()
            .any(|f| !f.text.trim().is_empty());

    let mut fields = col().w_full().gap(space::SM);
    for idx in 0..IPTC_FIELDS.len() {
        fields = fields.child(field_row(s, k, idx));
    }

    let add_row = row()
        .w_full()
        .items_center()
        .gap(space::XS)
        .child(
            el().grow(1.0).min_w(0.0).child(
                studio_text_field_compact(theme, "meta-kw-field").child(
                    text_input(&s.meta_editor.keyword_edit, ty::control_label(k))
                        .key("meta-kw-input")
                        .role("textbox")
                        .label("Add keyword")
                        .single_line()
                        .truncate_fade()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .color(theme.ink)
                        .placeholder("Add keyword (Places|Europe|Paris)…", theme.ink_faint)
                        .caret(theme.ink, theme.accent_ring)
                        .on_edit(|s: &mut AppState| &mut s.meta_editor.keyword_edit)
                        .on_input_key(|s: &mut AppState, ev: &KeyEvent, _tx| match ev.key {
                            Key::Enter => {
                                add_keyword_from_edit(s);
                                true
                            }
                            _ => false,
                        }),
                ),
            ),
        )
        .child(
            StudioButton::new("Add")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .on_press(add_keyword_from_edit)
                .build(theme),
        );

    let mut kw_list = col().w_full().gap(space::PILL_GAP);
    if s.meta_editor.keywords.is_empty() {
        kw_list = kw_list.child(
            text("No keywords yet.")
                .font(ty::caption(k))
                .color(theme.ink_faint),
        );
    } else {
        for (idx, kw) in s.meta_editor.keywords.iter().enumerate() {
            kw_list = kw_list.child(keyword_chip(k, idx, kw));
        }
    }

    let filtered = s.catalog.filtered_indices().len();
    let actions = row()
        .w_full()
        .gap(space::XS)
        .child(
            StudioButton::new(if dirty { "Apply •" } else { "Apply" })
                .variant(StudioButtonVariant::PrimaryCta)
                .compact(true)
                .on_press_tx(apply_editor_tx)
                .build(theme),
        )
        .child(
            StudioButton::new("Revert")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .on_press(on_photo_switch)
                .build(theme),
        )
        .child(
            StudioButton::new("Copy")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .on_press(copy_metadata)
                .build(theme),
        )
        .child({
            let paste_disabled = s.meta_editor.clipboard.is_none() || filtered == 0;
            with_disabled_cursor(
                StudioButton::new(format!("Paste ({filtered})"))
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .disabled(paste_disabled)
                    .on_press_tx(paste_metadata_to_filtered_tx)
                    .build(theme),
                paste_disabled,
            )
        });

    let xmp_row = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            text("Sync .xmp sidecar")
                .font(ty::control_label(k))
                .color(theme.ink_muted),
        )
        .child(
            StudioSwitch::new("sw-meta-xmp", "Sync .xmp sidecar", s.meta_editor.write_xmp)
                .on_toggle(|s: &mut AppState, _tx| {
                    s.meta_editor.write_xmp = !s.meta_editor.write_xmp
                })
                .build(theme),
        );

    let mut body = col().key("meta-iptc").w_full().gap(space::MD);
    if !has_photo {
        body = body.child(
            text("Open a photo to edit its metadata.")
                .font(ty::caption(k))
                .color(theme.ink_faint),
        );
    } else {
        body = body
            .child(fields)
            .child(
                text("Keywords")
                    .font(ty::group_label(k))
                    .color(theme.ink_faint),
            )
            .child(add_row)
            .child(kw_list)
            .child(xmp_row)
            .child(actions);
        if let Some(status) = &s.meta_editor.status {
            body = body.child(
                text(status.as_str())
                    .font(ty::caption(k))
                    .color(theme.accent),
            );
        }
    }
    crate::widgets::collapsible_section_card(
        k,
        "card-iptc-metadata",
        "IPTC Metadata",
        s.iptc_open,
        has_content,
        |s| s.toggle_tool_card_open(ToolCardId::IptcMetadata),
        s.hovered_info,
        InfoTip {
            title: "IPTC Metadata & Keywords",
            shortcut: None,
            description: "Edit non-destructive IPTC title, creator, copyright, location, and hierarchical keywords with optional .xmp sidecar sync.",
            cli_key: "dr meta  ·  MCP: darkrune_metadata",
            tier: "Tier 0 · Info",
        },
        None,
        body,
    )
}

/// Headless `--scene metadata` snapshot: Meta tab with sample IPTC fields & keywords.
pub fn scene_metadata(s: &mut AppState) {
    s.set_active_tab(crate::state::InspectorTab::Metadata);
    if let Some(meta) = s.catalog.active_meta_mut() {
        meta.iptc.title = "Alpine Twilight".to_owned();
        meta.iptc.headline = "Last light over the ridge".to_owned();
        meta.iptc.creator = "Darkrune Studio".to_owned();
        meta.iptc.copyright = "© 2026 Darkrune Studio".to_owned();
        meta.iptc.city = "Zermatt".to_owned();
        meta.iptc.country = "Switzerland".to_owned();
        meta.iptc.add_keyword("Places|Europe|Switzerland|Zermatt");
        meta.iptc.add_keyword("Landscape|Mountains");
        meta.iptc.add_keyword("Golden Hour");
    }
    on_photo_switch(s);
    s.meta_editor.clipboard = Some(active_iptc(s));
    refresh_rename_preview(s);
    s.albums.albums = vec![darkrune_core::albums::SmartAlbum {
        name: "Five Stars".to_owned(),
        match_mode: darkrune_core::albums::MatchMode::All,
        rules: vec![darkrune_core::albums::AlbumRule::MinRating(5)],
    }];
    crate::albums_view::compute_facets_now(s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_load_buffer_dirty_and_keywords() {
        let mut s = AppState::default();
        if let Some(m) = s.catalog.active_meta_mut() {
            m.iptc.title = "Saved".to_owned();
        }
        on_photo_switch(&mut s);
        assert_eq!(s.meta_editor.fields[0].text, "Saved");
        assert!(!s.meta_editor.is_dirty(&active_iptc(&s)));
        s.meta_editor.keyword_edit = TextEdit::new("Places|Europe|Paris, Golden Hour");
        add_keyword_from_edit(&mut s);
        assert_eq!(
            s.meta_editor.keywords,
            vec!["Places|Europe|Paris", "Golden Hour"]
        );
        assert!(s.meta_editor.is_dirty(&active_iptc(&s)));
        // Copy → clipboard holds the saved (not buffered) metadata.
        copy_metadata(&mut s);
        assert_eq!(s.meta_editor.clipboard.as_ref().unwrap().title, "Saved");
    }

    #[test]
    fn meta_apply_is_metadata_only_and_switch_autosaves_typed_fields() {
        let dir = std::env::temp_dir().join(format!("rune_meta_apply_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        let b = dir.join("b.jpg");
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"y").unwrap();
        let mut s = AppState {
            demo_mode: false,
            ..AppState::default()
        };
        s.catalog
            .load_paths(Some(dir.clone()), vec![a.clone(), b.clone()]);
        s.catalog.select_index(0);
        on_photo_switch(&mut s);

        // Unsaved develop edit in memory (as `update_active_recipe` leaves it).
        let saved_exposure = s.catalog.active_meta().unwrap().recipe.exposure;
        s.catalog.active_meta_mut().unwrap().recipe.exposure = saved_exposure + 1.5;

        // "Apply metadata" writes IPTC only; the on-disk recipe stays the saved one.
        s.meta_editor.fields[0] = TextEdit::new("Title A");
        let patch = editor_patch(&s).unwrap().unwrap();
        assert!(write_meta_patch(&mut s, &a, &patch).unwrap());
        s.meta_editor.load(
            Some(a.clone()),
            &s.catalog.active_meta().unwrap().iptc.clone(),
        );
        let disk = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(disk.iptc.title, "Title A");
        assert!((disk.recipe.exposure - saved_exposure).abs() < 1e-6);
        let entry = s.catalog.active_meta().unwrap();
        assert_eq!(entry.revision, disk.revision);
        assert!((entry.recipe.exposure - (saved_exposure + 1.5)).abs() < 1e-6);

        // Typed-but-unapplied fields are auto-applied to the outgoing photo on switch, without
        // reverting a field `dr meta` changed on disk meanwhile.
        s.meta_editor.fields[0] = TextEdit::new("Typed, never applied");
        let mut external = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        external.iptc.city = "Paris".to_owned();
        external.save_sidecar_in_place(&a).unwrap();
        let disk = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        let rev_before = disk.revision;
        s.catalog.select_index(1);
        on_photo_switch(&mut s);
        let disk = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(disk.iptc.title, "Typed, never applied");
        assert_eq!(disk.iptc.city, "Paris");
        assert!(disk.revision > rev_before);
        assert_eq!(s.catalog.entries[0].meta.iptc.title, "Typed, never applied");
        assert_eq!(s.meta_editor.for_path.as_deref(), Some(b.as_path()));
        // A clean switch writes nothing for `b`.
        s.catalog.select_index(0);
        on_photo_switch(&mut s);
        assert!(PhotoMeta::load_sidecar(&b).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gui_autosave_merges_onto_newer_external_sidecar_revision() {
        let dir = std::env::temp_dir().join(format!("rune_autosave_merge_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        std::fs::write(&a, b"x").unwrap();
        let mut s = AppState {
            demo_mode: false,
            ..AppState::default()
        };
        s.catalog.load_paths(Some(dir.clone()), vec![a.clone()]);
        s.catalog.select_index(0);
        Arc::make_mut(&mut s.image).source_path = Some(a.clone());
        s.saved_recipe = s.catalog.entries[0].meta.recipe.clone();
        s.recipe = s.saved_recipe.clone();
        s.recipe.exposure += 1.0;
        assert_eq!(s.catalog.entries[0].meta.revision, 0);

        // `dr meta` / `dr cull` write while the GUI holds the photo open.
        let mut external = PhotoMeta::default();
        external.iptc.creator = "CLI".to_owned();
        external.rating = 4;
        external.save_sidecar_in_place(&a).unwrap();
        let ext_rev = PhotoMeta::load_sidecar(&a).unwrap().unwrap().revision;

        s.autosave_dirty_entry_sidecar(0);
        let disk = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(disk.iptc.creator, "CLI", "GUI autosave clobbered dr meta");
        assert_eq!(disk.rating, 4);
        assert!((disk.recipe.exposure - s.recipe.exposure).abs() < 1e-6);
        assert!(disk.revision > ext_rev);
        assert_eq!(s.catalog.entries[0].meta.iptc.creator, "CLI");
        assert_eq!(s.catalog.entries[0].meta.revision, disk.revision);
        assert!(!s.is_dirty());

        // `dr rename` moved the photo: no orphan sidecar under the old name.
        std::fs::rename(&a, dir.join("c.jpg")).unwrap();
        s.recipe.exposure += 0.5;
        s.autosave_dirty_entry_sidecar(0);
        assert_eq!(
            PhotoMeta::load_sidecar(&a).unwrap().unwrap().revision,
            disk.revision
        );
        assert!(s.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_metadata_and_renames_sync_into_catalog() {
        let mut s = AppState::default();
        on_photo_switch(&mut s);
        let path = s.catalog.active_path().unwrap().to_path_buf();
        let mut disk = PhotoMeta {
            revision: 9,
            ..PhotoMeta::default()
        };
        disk.iptc.creator = "Agent".to_owned();
        assert!(reload_entry_metadata(&mut s, &path, &disk));
        assert_eq!(s.catalog.active_meta().unwrap().iptc.creator, "Agent");
        assert_eq!(s.catalog.active_meta().unwrap().revision, 9);
        assert_eq!(s.meta_editor.fields[3].text, "Agent");
        // Unapplied GUI typing is never clobbered by a later agent write.
        s.meta_editor.fields[0] = TextEdit::new("Typing…");
        disk.iptc.city = "Paris".to_owned();
        reload_entry_metadata(&mut s, &path, &disk);
        assert_eq!(s.meta_editor.fields[0].text, "Typing…");
        assert_eq!(s.catalog.active_meta().unwrap().iptc.city, "Paris");

        let new_path = path.with_file_name("Renamed_0001.jpg");
        assert!(apply_renames(&mut s, &[(path, new_path.clone())]));
        assert_eq!(s.catalog.active_path(), Some(new_path.as_path()));
        assert_eq!(s.meta_editor.for_path.as_deref(), Some(new_path.as_path()));
    }

    #[test]
    fn renaming_a_stack_representative_keeps_its_stack_visible() {
        let mut s = AppState::default();
        s.catalog.entries = ["/tmp/rs-a.jpg", "/tmp/rs-b.jpg"]
            .iter()
            .map(|p| darkrune_core::SessionEntry::new(PathBuf::from(p), Default::default()))
            .collect();
        s.catalog.active_index = Some(0);
        s.similar.enabled = true;
        s.similar.stacks = vec![vec!["/tmp/rs-a.jpg".into(), "/tmp/rs-b.jpg".into()]];
        assert_eq!(crate::similar::collapse_visible(&s, vec![0, 1]), vec![0]);
        assert!(apply_renames(
            &mut s,
            &[("/tmp/rs-a.jpg".into(), "/tmp/rs-z.jpg".into())]
        ));
        // The renamed representative still heads its (collapsed) stack.
        assert_eq!(crate::similar::collapse_visible(&s, vec![0, 1]), vec![0]);
        assert_eq!(
            s.similar.stack_of(Path::new("/tmp/rs-z.jpg")),
            Some((0, 0, 2))
        );
    }

    #[cfg(unix)]
    #[test]
    fn external_sync_matches_non_canonical_agent_paths() {
        // macOS `/var` → `/private/var`: agents may spell a catalog photo's path differently.
        let dir = std::env::temp_dir().join(format!("rune_meta_canon_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let canon_dir = std::fs::canonicalize(&dir).unwrap();
        let photo = canon_dir.join("a.jpg");
        std::fs::write(&photo, b"x").unwrap();
        let mut s = AppState::default();
        s.catalog.entries = vec![darkrune_core::SessionEntry::new(
            photo.clone(),
            Default::default(),
        )];
        s.catalog.active_index = Some(0);
        let link = canon_dir.with_file_name(format!("rune_meta_canon_link_{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&canon_dir, &link).unwrap();
        let agent_spelling = link.join("a.jpg");
        let mut disk = PhotoMeta {
            revision: 4,
            ..PhotoMeta::default()
        };
        disk.iptc.creator = "Agent".to_owned();
        assert!(reload_entry_metadata(&mut s, &agent_spelling, &disk));
        assert_eq!(s.catalog.entries[0].meta.iptc.creator, "Agent");
        assert_eq!(s.catalog.entries[0].meta.revision, 4);

        let renamed = canon_dir.join("b.jpg");
        std::fs::rename(&photo, &renamed).unwrap();
        assert!(apply_renames(
            &mut s,
            &[(link.join("a.jpg"), link.join("b.jpg"))]
        ));
        assert_eq!(s.catalog.entries[0].path, renamed);
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
