//! Meta-tab Smart Albums & faceted filter card (GUI surface of `dr facets` / `dr album` /
//! MCP `darkrune_albums`).

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use darkrune_core::albums::{
    AlbumRule, Facets, MatchMode, PhotoFacts, SessionSettings, SmartAlbum, compute_facets,
};
use darkrune_core::{CullFilter, ToolCardId};
use darkrune_decode::facets::photo_facts_with_meta;
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text, text_input};
use rune_kit::Kit;

use crate::state::{AppState, InfoTip};
use crate::tokens::{self, border, space, ty};
use crate::ui::{StudioButton, StudioButtonVariant, studio_text_field_compact};

/// GUI Smart Album / facet state.
pub struct AlbumsState {
    pub albums: Vec<SmartAlbum>,
    pub loaded_for: Option<PathBuf>,
    pub name_edit: TextEdit,
    pub facets: Option<Facets>,
    pub status: Option<String>,
}

impl Default for AlbumsState {
    fn default() -> Self {
        Self {
            albums: Vec::new(),
            loaded_for: None,
            name_edit: TextEdit::new(""),
            facets: None,
            status: None,
        }
    }
}

impl AlbumsState {
    pub fn hash_ui_state(&self, h: &mut impl Hasher) {
        self.loaded_for.hash(h);
        self.albums.len().hash(h);
        for a in &self.albums {
            a.name.hash(h);
            std::mem::discriminant(&a.match_mode).hash(h);
            a.rules.len().hash(h);
        }
        crate::state::hash_text_edit(&self.name_edit, h);
        self.facets.is_some().hash(h);
        if let Some(f) = &self.facets {
            f.total.hash(h);
            f.camera.hash(h);
            f.lens.hash(h);
            f.iso.hash(h);
            f.date.hash(h);
            f.orientation.hash(h);
            f.rating.hash(h);
            f.flag.hash(h);
            f.color_tag.hash(h);
            f.keyword.hash(h);
        }
        self.status.hash(h);
    }
}

fn catalog_facts(s: &AppState) -> Vec<PhotoFacts> {
    s.catalog
        .entries
        .iter()
        .map(|e| photo_facts_with_meta(&e.path, &e.meta))
        .collect()
}

/// Applies (or clears) a membership filter, auto-saving / reloading like other filters.
pub fn set_album_filter_tx(
    s: &mut AppState,
    filter: Option<(String, HashSet<PathBuf>)>,
    tx: &mut Tx,
) {
    s.catalog.update_active_recipe(s.recipe.clone());
    let prev = s.catalog.active_index;
    s.catalog.set_album_filter(filter);
    if s.catalog.active_index != prev && s.catalog.active_index.is_some() {
        if let Some(prev_idx) = prev {
            s.autosave_dirty_entry_sidecar(prev_idx);
        }
        s.load_active_catalog_photo_tx(tx);
    }
    s.sync_window_state(tx);
}

/// Loads Smart Albums from the session folder's `.darkrune-session.json`.
pub fn reload_albums(s: &mut AppState) {
    let folder = s.catalog.folder.clone();
    s.albums.loaded_for = folder.clone();
    s.albums.albums = folder
        .as_deref()
        .and_then(|f| SessionSettings::load(f).ok())
        .map(|st| st.smart_albums)
        .unwrap_or_default();
}

fn apply_album_tx(s: &mut AppState, idx: usize, tx: &mut Tx) {
    let Some(album) = s.albums.albums.get(idx).cloned() else {
        return;
    };
    let members: HashSet<PathBuf> = catalog_facts(s)
        .into_iter()
        .filter(|f| album.matches(f))
        .map(|f| f.path)
        .collect();
    s.albums.status = Some(format!("{}: {} photo(s)", album.name, members.len()));
    set_album_filter_tx(s, Some((album.name, members)), tx);
}

fn apply_rule_tx(s: &mut AppState, label: String, rule: AlbumRule, tx: &mut Tx) {
    let members: HashSet<PathBuf> = catalog_facts(s)
        .into_iter()
        .filter(|f| rule.matches(f))
        .map(|f| f.path)
        .collect();
    s.albums.status = Some(format!("{label}: {} photo(s)", members.len()));
    set_album_filter_tx(s, Some((label, members)), tx);
}

/// Saves the current filmstrip filters (rating / picks, color tag, search) as a Smart Album.
pub fn save_current_filters_tx(s: &mut AppState, tx: &mut Tx) {
    let Some(folder) = s.catalog.folder.clone() else {
        s.albums.status = Some("Open a folder session to save Smart Albums".to_owned());
        return;
    };
    let mut rules = Vec::new();
    match s.catalog.filter {
        CullFilter::All => {}
        CullFilter::PicksOnly => rules.push(AlbumRule::Flag(darkrune_core::CullFlag::Pick)),
        CullFilter::MinRating(r) => rules.push(AlbumRule::MinRating(r)),
    }
    if let Some(tag) = s.catalog.color_tag_filter {
        rules.push(AlbumRule::ColorTag(tag));
    }
    let q = s.catalog.search_query.trim();
    if !q.is_empty() {
        rules.push(AlbumRule::Text(q.to_owned()));
    }
    let album = SmartAlbum {
        name: s.albums.name_edit.text.clone(),
        match_mode: MatchMode::All,
        rules,
    };
    let result = SessionSettings::load(&folder).and_then(|mut st| {
        st.upsert(&album)?;
        st.save(&folder)
    });
    s.albums.status = Some(match result {
        Ok(_) => {
            s.albums.name_edit.clear();
            format!("Saved Smart Album '{}'", album.name.trim())
        }
        Err(e) => format!("Save failed: {e}"),
    });
    reload_albums(s);
    s.sync_window_state(tx);
}

fn delete_album_tx(s: &mut AppState, idx: usize, tx: &mut Tx) {
    let (Some(folder), Some(album)) = (s.catalog.folder.clone(), s.albums.albums.get(idx).cloned())
    else {
        return;
    };
    if let Ok(mut st) = SessionSettings::load(&folder)
        && st.remove(&album.name)
    {
        let _ = st.save(&folder);
    }
    reload_albums(s);
    s.sync_window_state(tx);
}

/// Computes facet counts over the whole catalog (in-memory metadata + EXIF).
pub fn compute_facets_now(s: &mut AppState) {
    let facts = catalog_facts(s);
    s.albums.facets = Some(compute_facets(&facts));
}

fn chip(k: &Kit, key: String, label: String, active: bool) -> El {
    let theme = tokens::active_theme();
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .press_scale(0.97)
        .min_w(0.0)
        .max_w(crate::widgets::active_card_inner_w())
        .h(24.0)
        .px(space::MD)
        .items_center()
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if active {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .hover(theme.recessed_hover)
        .border(
            border::HAIRLINE,
            if active {
                theme.accent.alpha(0.42)
            } else {
                theme.border
            },
        )
        .mark(if active {
            crate::ui::lighting::MARK_PILL
        } else {
            crate::ui::lighting::MARK_CONTROL
        })
        .child(
            text(label)
                .font(if active {
                    ty::button_compact(k)
                } else {
                    ty::button_compact_rest(k)
                })
                .color(if active { theme.accent } else { theme.ink })
                .truncate_fade(),
        )
}

fn facet_row(k: &Kit, title: &'static str, entries: Vec<(String, usize, AlbumRule)>) -> El {
    let theme = tokens::active_theme();
    let mut wrap = row().w_full().gap(space::XS).flex_wrap();
    for (i, (value, count, rule)) in entries.into_iter().take(8).enumerate() {
        let label = format!("{value} · {count}");
        let filter_label = format!("{title}: {value}");
        wrap = wrap.child(
            chip(k, format!("facet-{title}-{i}"), label, false).on_press(
                move |s: &mut AppState, tx: &mut rune::Tx| {
                    apply_rule_tx(s, filter_label.clone(), rule.clone(), tx);
                },
            ),
        );
    }
    col()
        .w_full()
        .gap(space::XS)
        .child(text(title).font(ty::group_label(k)).color(theme.ink_faint))
        .child(wrap)
}

/// "Smart Albums & Facets" card in the Info tab.
pub fn albums_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let active_label = s.catalog.album_filter.as_ref().map(|(l, _)| l.clone());
    let modified = active_label.is_some() || !s.albums.albums.is_empty();
    let mut card = col().key("meta-albums").w_full().gap(space::SM);

    let mut list = row().w_full().gap(space::XS).flex_wrap();
    list = list.child(
        chip(
            k,
            "album-all".to_owned(),
            "All photos".to_owned(),
            active_label.is_none(),
        )
        .on_press(|s: &mut AppState, tx: &mut rune::Tx| set_album_filter_tx(s, None, tx)),
    );
    for (idx, album) in s.albums.albums.iter().enumerate() {
        let active = active_label.as_deref() == Some(album.name.as_str());
        list = list.child(
            chip(k, format!("album-{idx}"), album.name.clone(), active)
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| apply_album_tx(s, idx, tx)),
        );
    }
    card = card.child(list);
    if let Some(label) = &active_label
        && !s.albums.albums.iter().any(|a| &a.name == label)
    {
        card = card.child(
            text(format!("Filter: {label}"))
                .font(ty::caption(k))
                .color(theme.accent)
                .truncate_fade(),
        );
    }
    if let Some(idx) = active_label
        .as_deref()
        .and_then(|l| s.albums.albums.iter().position(|a| a.name == l))
    {
        card = card.child(
            StudioButton::new("Delete album")
                .variant(StudioButtonVariant::Danger)
                .compact(true)
                .on_press_tx(move |s: &mut AppState, tx| delete_album_tx(s, idx, tx))
                .build(theme),
        );
    }

    card = card.child(
        row()
            .w_full()
            .items_center()
            .gap(space::XS)
            .child(
                el().grow(1.0).min_w(0.0).child(
                    studio_text_field_compact(theme, "albums-name-field").child(
                        text_input(&s.albums.name_edit, ty::control_label(k))
                            .key("albums-name-input")
                            .role("textbox")
                            .label("Smart Album name")
                            .single_line()
                            .truncate_fade()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .color(theme.ink)
                            .placeholder("Album name from current filters…", theme.ink_faint)
                            .caret(theme.ink, theme.accent_ring)
                            .on_edit(|s: &mut AppState| &mut s.albums.name_edit)
                            .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx| match ev.key {
                                Key::Enter => {
                                    save_current_filters_tx(s, tx);
                                    true
                                }
                                _ => false,
                            }),
                    ),
                ),
            )
            .child(
                StudioButton::new("Save")
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .on_press_tx(save_current_filters_tx)
                    .build(theme),
            ),
    );

    match &s.albums.facets {
        None => {
            card = card.child(
                StudioButton::new("Compute facets")
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .on_press(compute_facets_now)
                    .build(theme),
            );
        }
        Some(f) => {
            let by_count = |m: &std::collections::BTreeMap<String, usize>| {
                let mut v: Vec<(String, usize)> = m.iter().map(|(a, b)| (a.clone(), *b)).collect();
                v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                v
            };
            let rating: Vec<_> = by_count(&f.rating)
                .into_iter()
                .filter_map(|(v, c)| {
                    v.parse::<u8>()
                        .ok()
                        .map(|r| (format!("{r}★"), c, AlbumRule::Rating(r)))
                })
                .collect();
            let camera: Vec<_> = by_count(&f.camera)
                .into_iter()
                .filter(|(v, _)| v != "unknown")
                .map(|(v, c)| (v.clone(), c, AlbumRule::Camera(v)))
                .collect();
            let keyword: Vec<_> = by_count(&f.keyword)
                .into_iter()
                .map(|(v, c)| (v.replace('|', " › "), c, AlbumRule::Keyword(v)))
                .collect();
            let orientation: Vec<_> = by_count(&f.orientation)
                .into_iter()
                .filter(|(v, _)| v != "unknown")
                .map(|(v, c)| (v.clone(), c, AlbumRule::Orientation(v)))
                .collect();
            for (title, entries) in [
                ("Rating", rating),
                ("Camera", camera),
                ("Orientation", orientation),
                ("Keyword", keyword),
            ] {
                if !entries.is_empty() {
                    card = card.child(facet_row(k, title, entries));
                }
            }
            card = card.child(
                StudioButton::new("Refresh facets")
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .on_press(compute_facets_now)
                    .build(theme),
            );
        }
    }
    if let Some(status) = &s.albums.status {
        card = card.child(
            text(status.as_str())
                .font(ty::caption(k))
                .color(theme.accent)
                .truncate_fade(),
        );
    }
    crate::widgets::collapsible_section_card(
        k,
        "card-smart-albums",
        "Smart Albums & Facets",
        s.smart_albums_open,
        modified,
        |s| s.toggle_tool_card_open(ToolCardId::SmartAlbums),
        s.hovered_info,
        InfoTip {
            title: "Smart Albums & Facets",
            shortcut: None,
            description: "Save live rule-based Smart Albums from your current filters and explore EXIF camera, rating, orientation, and keyword facets.",
            cli_key: "dr album  ·  dr facets  ·  MCP: darkrune_albums",
            tier: "Tier 1 · Info",
        },
        None,
        card,
    )
}
