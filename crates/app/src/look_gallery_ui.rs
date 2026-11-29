//! Card 3 — `LOOKS & KNOWLEDGE` Gallery (Studio Mode).
//!
//! Features:
//! - Category filter pills (`All | Film | Print | Moody | B&W | Saved`)
//! - 2-column visual Look cards with mini 3-dot palette/substrate DNA chips, name,
//!   category/mood tag, 1-click Apply (`apply_look_to_recipe`), and quick `Remix`
//!   button (`remix_looks` 50/50 with active Look)
//! - Collapsible **Creative Knowledge** drawer browsing all 20 film stocks, 12 paper
//!   substrates, and 15 coupled analog rules from `creative_knowledge_base()`, plus
//!   1-click **`Suggest for Photo`** powered by `suggest_looks_for_analysis`.

use rune::{Cursor, El, Haptic, col, el, icon, row, text};
use rune_editor_core::looks::builtin_looks_ref;
use rune_editor_core::{
    CreativeLayer, CreativeLayerKind, CreativeLayerOp, CreativeLook, TextureStackMode,
    creative_knowledge_base, resolve_look,
};
use rune_kit::Kit;

use crate::state::{AppState, InfoTip};
use crate::studio_panel::{
    ICON_REMIX_BLEND, ICON_STUDIO_SPARK, KnowledgeDrawerTab, LookGalleryFilter, studio_chip,
    tiny_swatch_dot,
};
use crate::tokens::{self, border, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioTheme, collapsible_studio_card, studio_disclosure_row, studio_hairline,
};
use crate::widgets::info_badge;

/// Curated 3-dot aesthetic/substrate palette DNA chips for built-in and custom Looks.
fn look_dna_palette(look: &CreativeLook) -> [[f32; 3]; 3] {
    match look.id.as_str() {
        "portra_400_cotton" => [[0.92, 0.78, 0.62], [0.56, 0.48, 0.38], [0.96, 0.94, 0.89]],
        "cinestill_800t_halation" => [[0.14, 0.42, 0.48], [0.95, 0.28, 0.14], [0.98, 0.72, 0.28]],
        "ilford_hp5_baryta" => [[0.14, 0.14, 0.15], [0.56, 0.55, 0.53], [0.92, 0.90, 0.86]],
        "trix_400_xerox_zine" => [[0.08, 0.08, 0.08], [0.42, 0.42, 0.42], [0.96, 0.94, 0.88]],
        "velvia_50_slide_chrome" => [[0.16, 0.56, 0.36], [0.84, 0.28, 0.46], [0.22, 0.48, 0.88]],
        "classic_chrome_editorial" => [[0.24, 0.34, 0.42], [0.76, 0.56, 0.38], [0.94, 0.92, 0.87]],
        "dreamy_promist_pastel" => [[0.76, 0.88, 0.86], [0.95, 0.84, 0.78], [0.98, 0.97, 0.94]],
        "polaroid_sx70_instant" => [[0.22, 0.36, 0.35], [0.86, 0.76, 0.56], [0.96, 0.94, 0.88]],
        "cyanotype_sunprint" => [[0.06, 0.16, 0.36], [0.18, 0.42, 0.66], [0.94, 0.93, 0.88]],
        "risograph_duotone_print" => [[0.10, 0.22, 0.54], [0.92, 0.30, 0.24], [0.98, 0.95, 0.85]],
        "expired_fog_35mm" => [[0.94, 0.44, 0.16], [0.88, 0.72, 0.28], [0.28, 0.34, 0.26]],
        "bleached_cine_noir" => [[0.10, 0.28, 0.24], [0.36, 0.52, 0.46], [0.86, 0.68, 0.38]],
        "kodak_gold_sunburst" => [[0.94, 0.74, 0.34], [0.82, 0.42, 0.26], [0.36, 0.64, 0.74]],
        "distressed_darkroom_print" => [[0.16, 0.15, 0.14], [0.64, 0.60, 0.54], [0.95, 0.92, 0.84]],
        _ => {
            // Deterministic palette from tags/family for user saved & remixed looks
            if look.tags.iter().any(|t| t == "bw" || t == "monochrome") {
                [[0.15, 0.15, 0.16], [0.55, 0.55, 0.55], [0.92, 0.91, 0.88]]
            } else if look.mood.iter().any(|m| m == "nocturnal" || m == "cool") {
                [[0.16, 0.36, 0.52], [0.76, 0.34, 0.28], [0.88, 0.86, 0.82]]
            } else {
                [[0.84, 0.64, 0.44], [0.46, 0.54, 0.48], [0.95, 0.92, 0.86]]
            }
        }
    }
}

fn look_matches_filter(look: &CreativeLook, is_saved: bool, filter: LookGalleryFilter) -> bool {
    match filter {
        LookGalleryFilter::All => true,
        LookGalleryFilter::Saved => is_saved,
        LookGalleryFilter::Bw => {
            look.tags
                .iter()
                .chain(&look.mood)
                .any(|t| matches!(t.as_str(), "bw" | "monochrome" | "silver-gelatin" | "zine"))
                || look
                    .dna
                    .aesthetic_family
                    .to_ascii_lowercase()
                    .contains("b&w")
        }
        LookGalleryFilter::Print => {
            look.tags.iter().chain(&look.mood).any(|t| {
                matches!(
                    t.as_str(),
                    "cotton"
                        | "baryta"
                        | "print"
                        | "cyanotype"
                        | "risograph"
                        | "halftone"
                        | "instant"
                        | "contact-sheet"
                        | "zine"
                        | "archival"
                        | "darkroom"
                )
            }) || look
                .dna
                .aesthetic_family
                .to_ascii_lowercase()
                .contains("print")
        }
        LookGalleryFilter::Moody => look.tags.iter().chain(&look.mood).any(|t| {
            matches!(
                t.as_str(),
                "moody" | "nocturnal" | "neon" | "noir" | "gritty" | "cinema" | "cinematic" | "raw"
            )
        }),
        LookGalleryFilter::Film => {
            !is_saved
                && !look.tags.iter().any(|t| t == "bw" || t == "monochrome")
                && (look.dna.stock_id.is_some()
                    || look.tags.iter().any(|t| {
                        matches!(
                            t.as_str(),
                            "film" | "editorial" | "slide" | "tungsten" | "warm"
                        )
                    }))
        }
    }
}

fn look_card_tile(
    s: &AppState,
    k: &Kit,
    theme: &StudioTheme,
    look: &CreativeLook,
    is_saved: bool,
) -> El {
    let is_active = s
        .recipe
        .active_look
        .as_ref()
        .is_some_and(|m| m.id == look.id);
    let dots = look_dna_palette(look);
    let mood_tag = if is_saved {
        "Saved".to_owned()
    } else if !look.dna.aesthetic_family.is_empty() {
        look.dna.aesthetic_family.clone()
    } else {
        look.mood
            .first()
            .cloned()
            .unwrap_or_else(|| "Analog".to_owned())
    };

    let look_id_apply = look.id.clone();
    let look_id_remix = look.id.clone();

    let dots_row = row()
        .items_center()
        .gap(3.0)
        .child(tiny_swatch_dot(theme, dots[0], 7.0))
        .child(tiny_swatch_dot(theme, dots[1], 7.0))
        .child(tiny_swatch_dot(theme, dots[2], 7.0));

    let remix_btn = row()
        .key(format!("btn-look-remix-{}", look.id))
        .role("button")
        .label(format!("Remix with {}", look.name))
        .help(format!("50/50 Remix current Look with {}", look.name))
        .cursor(Cursor::Default)
        .focusable(true)
        .press_scale(0.95)
        .h(20.0)
        .px(space::XS)
        .center()
        .gap(3.0)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .hover(theme.accent_soft)
        .border(border::HAIRLINE, theme.border)
        .child(
            icon(&ICON_REMIX_BLEND, 9.5)
                .color(theme.ink_muted)
                .a11y_hidden(),
        )
        .child(text("Remix").font(ty::mono_micro(k)).color(theme.ink_muted))
        .on_press_tx(move |s: &mut AppState, tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            s.remix_with_look_id_tx(&look_id_remix, tx);
        });

    col()
        .key(format!("look-card-{}", look.id))
        .role("button")
        .label(format!("Apply Look {}", look.name))
        .help(look.description.clone())
        .checked(is_active)
        .cursor(Cursor::Default)
        .focusable(true)
        .press_scale(0.985)
        .grow(1.0)
        .min_w(0.0)
        .padding(space::MD)
        .gap(space::SM)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(if is_active {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .hover(if is_active {
            theme.accent_soft
        } else {
            theme.recessed_hover
        })
        .border(
            if is_active {
                border::REGULAR
            } else {
                border::HAIRLINE
            },
            if is_active {
                theme.accent.alpha(0.55)
            } else {
                theme.border
            },
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::XS)
                .child(dots_row)
                .child(remix_btn),
        )
        .child(
            col()
                .w_full()
                .gap(1.0)
                .child(
                    text(look.name.clone())
                        .font(ty::control_label_medium(k))
                        .color(if is_active { theme.accent } else { theme.ink })
                        .truncate_fade(),
                )
                .child(
                    text(mood_tag)
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint)
                        .truncate_fade(),
                ),
        )
        .on_press_tx(move |s: &mut AppState, tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            s.apply_creative_look_by_id_tx(&look_id_apply, 1.0, tx);
        })
}

fn knowledge_drawer_body(s: &AppState, k: &Kit, theme: &StudioTheme) -> El {
    let kb = creative_knowledge_base();
    let mut wrap = col()
        .key("studio-knowledge-drawer")
        .w_full()
        .gap(space::ROW_GAP);

    // 1-click "Suggest for Photo" powered by suggest_looks_for_analysis
    wrap = wrap.child(
        StudioButton::new("Suggest Looks for This Photo")
            .key("btn-studio-suggest-photo")
            .icon(&ICON_STUDIO_SPARK)
            .variant(StudioButtonVariant::Secondary)
            .compact(true)
            .full_width(true)
            .help("Analyze tonal key, skin coverage & clipping to recommend tailored analog Looks")
            .on_press_tx(|s: &mut AppState, tx| {
                s.suggest_looks_for_current_photo_tx(tx);
            })
            .build(theme),
    );

    if !s.studio.suggestions.is_empty() {
        let mut sug_col = col()
            .key("studio-suggestions-list")
            .w_full()
            .padding(space::MD)
            .gap(space::SM)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.accent.alpha(0.35))
            .child(
                text("RECOMMENDED FOR THIS PHOTO")
                    .font(ty::mono_micro(k))
                    .color(theme.accent),
            );

        for sug in s.studio.suggestions.iter().take(3) {
            let lid = sug.look_id.clone();
            let intensity = sug.suggested_intensity;
            sug_col = sug_col.child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(space::XS)
                            .child(
                                text(sug.look_name.clone())
                                    .font(ty::control_label_medium(k))
                                    .color(theme.ink)
                                    .truncate_fade(),
                            )
                            .child(studio_chip(
                                k,
                                theme,
                                format!("btn-apply-sug-{}", sug.look_id),
                                format!("Apply {:.0}%", intensity * 100.0),
                                false,
                                move |s: &mut AppState, tx| {
                                    if let Ok(look) = resolve_look(&lid, None) {
                                        s.apply_creative_look_tx(&look, intensity, tx);
                                    }
                                },
                            )),
                    )
                    .child(
                        text(sug.rationale.clone())
                            .font(ty::mono_micro(k))
                            .color(theme.ink_muted)
                            .wrap(),
                    ),
            );
        }
        wrap = wrap.child(sug_col);
    }

    // Knowledge tabs: Film Stocks | Substrates | Coupled Rules
    let tab_seg = StudioSegmented::new(
        "studio-kb-tabs",
        s.studio.knowledge_tab,
        vec![
            StudioSegment::new(KnowledgeDrawerTab::Stocks, "Stocks (20)"),
            StudioSegment::new(KnowledgeDrawerTab::Substrates, "Papers (12)"),
            StudioSegment::new(KnowledgeDrawerTab::Rules, "Rules (15)"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Creative Knowledge category")
    .on_select(|s: &mut AppState, tab, _tx| {
        s.studio.knowledge_tab = tab;
        s.bump_inspector_rev();
    })
    .build(theme);

    wrap = wrap.child(tab_seg);

    let mut items_col = col().w_full().gap(space::SM);
    match s.studio.knowledge_tab {
        KnowledgeDrawerTab::Stocks => {
            for stock in kb.film_stocks.iter().take(8) {
                items_col = items_col.child(
                    col()
                        .key(format!("kb-stock-{}", stock.id))
                        .w_full()
                        .padding(space::MD)
                        .gap(2.0)
                        .radius(theme.pill_radius)
                        .continuous_corners()
                        .fill(theme.recessed_bg)
                        .border(border::HAIRLINE, theme.border)
                        .child(
                            row()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(
                                    text(stock.name.clone())
                                        .font(ty::control_label_medium(k))
                                        .color(theme.ink),
                                )
                                .child(
                                    StudioBadge::new(format!("ISO {}", stock.iso))
                                        .mono(true)
                                        .tone(StudioBadgeTone::Neutral)
                                        .build(theme),
                                ),
                        )
                        .child(
                            text(stock.palette_signature.clone())
                                .font(ty::mono_micro(k))
                                .color(theme.ink_muted)
                                .wrap(),
                        ),
                );
            }
        }
        KnowledgeDrawerTab::Substrates => {
            for sub in kb.paper_substrates.iter().take(8) {
                let tex_id = sub.primary_texture_id.clone();
                let sec_id = sub.secondary_texture_id.clone();
                let sub_name = sub.name.clone();
                let mode = match sub.recommended_stack_mode.as_str() {
                    "paper_burn" => TextureStackMode::PaperBurn,
                    "soft_weave" => TextureStackMode::SoftWeave,
                    "single" => TextureStackMode::Single,
                    _ => TextureStackMode::ScreenDiff,
                };
                items_col = items_col.child(
                    col()
                        .key(format!("kb-sub-{}", sub.id))
                        .w_full()
                        .padding(space::MD)
                        .gap(space::XS)
                        .radius(theme.pill_radius)
                        .continuous_corners()
                        .fill(theme.recessed_bg)
                        .border(border::HAIRLINE, theme.border)
                        .child(
                            row()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap(space::XS)
                                .child(
                                    text(sub.name.clone())
                                        .font(ty::control_label_medium(k))
                                        .color(theme.ink)
                                        .truncate_fade(),
                                )
                                .child(studio_chip(
                                    k,
                                    theme,
                                    format!("btn-kb-add-sub-{}", sub.id),
                                    "+ Stack",
                                    false,
                                    move |s: &mut AppState, tx| {
                                        let mut layer = CreativeLayer::new(
                                            format!("sub_{}", tex_id),
                                            sub_name.clone(),
                                            CreativeLayerKind::TextureStack {
                                                texture_id: tex_id.clone(),
                                                secondary_texture_id: sec_id.clone(),
                                                mode: mode.clone(),
                                                pass_count: 2,
                                                scale: 1.0,
                                                contrast: 0.08,
                                                randomize_passes: true,
                                                tint: [1.0, 0.98, 0.94],
                                                tint_strength: 0.14,
                                            },
                                        );
                                        layer.opacity = 0.48;
                                        layer.fill_opacity = 0.65;
                                        s.apply_creative_layer_ops_tx(
                                            &[CreativeLayerOp::Add { layer, index: None }],
                                            format!("Added Paper Substrate: {sub_name}"),
                                            tx,
                                        );
                                    },
                                )),
                        )
                        .child(
                            text(sub.description.clone())
                                .font(ty::mono_micro(k))
                                .color(theme.ink_muted)
                                .wrap(),
                        ),
                );
            }
        }
        KnowledgeDrawerTab::Rules => {
            for rule in kb.recipe_rules.iter().take(6) {
                items_col = items_col.child(
                    col()
                        .key(format!("kb-rule-{}", rule.id))
                        .w_full()
                        .padding(space::MD)
                        .gap(2.0)
                        .radius(theme.pill_radius)
                        .continuous_corners()
                        .fill(theme.recessed_bg)
                        .border(border::HAIRLINE, theme.border)
                        .child(
                            text(rule.title.clone())
                                .font(ty::control_label_medium(k))
                                .color(theme.ink)
                                .wrap(),
                        )
                        .child(
                            text(rule.summary.clone())
                                .font(ty::mono_micro(k))
                                .color(theme.ink_muted)
                                .wrap(),
                        ),
                );
            }
        }
    }

    wrap.child(items_col)
}

/// Card 3 — `LOOKS & KNOWLEDGE` Gallery.
pub fn look_gallery_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let builtins = builtin_looks_ref();
    let user_count = s.studio.user_looks.len();

    let gallery_tip = InfoTip {
        title: "Looks & Creative Knowledge",
        shortcut: None,
        description: "Browse curated repeatable .rlook.json analog Looks, apply in 1 click, 50/50 Remix any Look with your current grade, or explore film stocks, paper substrates, and AI photo suggestions.",
        cli_key: "rd look list / apply  ·  rd creative kb suggest  ·  MCP: rune_creative_kb",
        tier: "Studio · Gallery",
    };

    // Category filter pills (All | Film | Print | Moody | B&W | Saved)
    let mut filter_row = row()
        .key("studio-look-filters")
        .w_full()
        .gap(space::XS)
        .flex_wrap();
    for filter in LookGalleryFilter::ALL {
        let is_active = s.studio.look_filter == filter;
        let label = if filter == LookGalleryFilter::Saved && user_count > 0 {
            format!("Saved ({user_count})")
        } else {
            filter.label().to_owned()
        };
        filter_row = filter_row.child(studio_chip(
            k,
            theme,
            format!("btn-look-filter-{}", filter.slug()),
            label,
            is_active,
            move |s: &mut AppState, _tx| {
                s.studio.look_filter = filter;
                s.bump_inspector_rev();
            },
        ));
    }

    let mut filtered: Vec<(&CreativeLook, bool)> = Vec::new();
    for l in &s.studio.user_looks {
        if look_matches_filter(l, true, s.studio.look_filter) {
            filtered.push((l, true));
        }
    }
    for l in builtins {
        if look_matches_filter(l, false, s.studio.look_filter) {
            filtered.push((l, false));
        }
    }

    let mut grid = col().key("studio-look-grid").w_full().gap(space::SM);
    if filtered.is_empty() {
        grid = grid.child(
            text(if s.studio.look_filter == LookGalleryFilter::Saved {
                "No saved Looks yet. Use Save in Look DNA to store your current stack as a repeatable .rlook.json."
            } else {
                "No Looks match this filter."
            })
            .font(ty::caption(k))
            .color(theme.ink_faint)
            .wrap(),
        );
    } else {
        for chunk in filtered.chunks(2) {
            let mut r = row().w_full().gap(space::SM);
            for &(look, is_saved) in chunk {
                r = r.child(look_card_tile(s, k, theme, look, is_saved));
            }
            if chunk.len() == 1 {
                r = r.child(el().grow(1.0).min_w(0.0).a11y_hidden());
            }
            grid = grid.child(r);
        }
    }

    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(filter_row)
        .child(grid)
        .child(studio_hairline(theme))
        .child(studio_disclosure_row(
            theme,
            "studio-knowledge-toggle",
            "Creative Knowledge & Suggest",
            s.studio.knowledge_open,
            s.studio.suggestions.len(),
            47,
            |s: &mut AppState| {
                s.studio.knowledge_open = !s.studio.knowledge_open;
                s.bump_inspector_rev();
            },
        ));

    if s.studio.knowledge_open {
        body = body.child(knowledge_drawer_body(s, k, theme));
    }

    let count_badge = Some(
        StudioBadge::new(if user_count > 0 {
            format!("14+{user_count}")
        } else {
            "14".to_owned()
        })
        .mono(true)
        .tone(StudioBadgeTone::Neutral)
        .build(theme),
    );

    collapsible_studio_card(
        theme,
        "card-look-gallery",
        "LOOKS & KNOWLEDGE",
        s.studio.look_gallery_open,
        s.recipe.active_look.is_some(),
        |s: &mut AppState| {
            s.studio.look_gallery_open = !s.studio.look_gallery_open;
            s.bump_inspector_rev();
        },
        Some(info_badge(
            k,
            gallery_tip,
            s.hovered_info.is_some_and(|h| h.title == gallery_tip.title),
        )),
        count_badge,
        body,
    )
}
