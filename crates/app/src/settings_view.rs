//! Redesigned Settings workspace for Darkrune (`Appearance & UI`,
//! `Workflow & Capture`, `Shortcuts`, `AI Models`, `Local MCP Server`,
//! `CLI & Agent Skill`, `Security & Storage`), built on the dual Light/Dark
//! Custom Studio UI library (`crate::ui::*`).

mod appearance;
mod cli_security;
mod mcp;
mod models;
mod shortcuts;
mod workflow;
mod workspace_ergonomics;

use darkrune_core::ModelId;
use rune::{
    Color, El, Haptic, Icon, ScrollSpec, Spring, TextEdit, col, el, icon, row, text, text_input,
};
use rune_kit::{Kit, ScrollBar as _, ScrollBarStyle};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, SettingsSection, ShortcutAction};
pub(crate) use crate::tokens::with_disabled_cursor;
use crate::tokens::{self, border, radius, size, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    AccentPreset, CardSurface, ICON_MOON, ICON_SUN, StudioBadge, StudioBadgeTone, StudioIconButton,
    StudioKeycap, StudioTheme, studio_card_padded, studio_hairline, studio_text_field,
};
use crate::widgets::info_badge;

struct SearchEntry {
    title: &'static str,
    section_label: &'static str,
    section: SettingsSection,
    keywords: &'static str,
}

const SEARCH_INDEX: &[SearchEntry] = &[
    SearchEntry {
        title: "Theme Mode (System / Light / Dark)",
        section_label: "Appearance & UI",
        section: SettingsSection::Appearance,
        keywords: "theme dark light system mode appearance color scheme",
    },
    SearchEntry {
        title: "App Icon (7 Grainy Studio Palettes)",
        section_label: "Appearance & UI",
        section: SettingsSection::Appearance,
        keywords: "app icon dock logo cobalt ochre carmine viridian aubergine prussian sienna charcoal amber",
    },
    SearchEntry {
        title: "Style Lab (Accent, Corners, Cards, Sliders)",
        section_label: "Appearance & UI",
        section: SettingsSection::Appearance,
        keywords: "style lab accent graphite cobalt vermilion sharp slight round shadow outline filled capsule paddle thin ring slider",
    },
    SearchEntry {
        title: "Ambient Image Lighting (Off / Subtle / Balanced / Studio)",
        section_label: "Appearance & UI",
        section: SettingsSection::Appearance,
        keywords: "ambient image lighting gi glow bounce rim shadow light emitting photo",
    },
    SearchEntry {
        title: "Inspector Position (Left / Right) & Editable Workspace",
        section_label: "Appearance & UI",
        section: SettingsSection::Appearance,
        keywords: "inspector position left right dock side pin histogram edit workspace customize panels toolbar reset layout",
    },
    SearchEntry {
        title: "Photo Canvas Mat & Inspector Navigation",
        section_label: "Appearance & UI",
        section: SettingsSection::Appearance,
        keywords: "canvas mat surround 18 gray dark match ui icon rail top tabs haptic trackpad",
    },
    SearchEntry {
        title: "Viewport Proof Margin (Compact / Studio / Exhibition)",
        section_label: "Workflow & Capture",
        section: SettingsSection::Workflow,
        keywords: "proof margin border framing gallery compact studio exhibition",
    },
    SearchEntry {
        title: "Hot Folder Auto-Ingest & Auto-Apply Style",
        section_label: "Workflow & Capture",
        section: SettingsSection::Workflow,
        keywords: "hot folder watch tether ingest auto apply style arrival",
    },
    SearchEntry {
        title: "Auto Adjust Scope Checklist",
        section_label: "Workflow & Capture",
        section: SettingsSection::Workflow,
        keywords: "auto adjust tone wb white balance exposure hdr contrast levels rotate keystone dehaze ca",
    },
    SearchEntry {
        title: "Custom Keyboard Shortcuts & Key Rebinding",
        section_label: "Shortcuts",
        section: SettingsSection::Shortcuts,
        keywords: "keyboard shortcuts keycap remap rebind loupe crop mask brush pick reject export html",
    },
    SearchEntry {
        title: "AI Models & Segmentation Engine (Apple Vision, SAM 2.1, SAM 3)",
        section_label: "AI Models",
        section: SettingsSection::AiModels,
        keywords: "ai models segmentation sam 2.1 sam 3 apple vision ane onnx download neural mask",
    },
    SearchEntry {
        title: "Local MCP Server, Port & Quick Connect",
        section_label: "Local MCP Server",
        section: SettingsSection::AgentMcp,
        keywords: "mcp local server port 37420 37421 38080 streamable http stdio claude cursor live canvas edits tools",
    },
    SearchEntry {
        title: "Headless CLI (dr) & Agent SKILL.md",
        section_label: "CLI & Agent Skill",
        section: SettingsSection::CliAndSkill,
        keywords: "cli dr darkrune terminal skill.md schema analyze edit diff parity",
    },
    SearchEntry {
        title: "Security, 127.0.0.1 Loopback & settings.json",
        section_label: "Security & Storage",
        section: SettingsSection::Security,
        keywords: "security loopback origin host atomic sidecar originals storage settings.json preview",
    },
];

/// Full-workspace Settings view shown when `s.show_settings` is `true`.
pub fn settings_view(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let sidebar = settings_sidebar(s, theme);
    let content = match s.settings_section {
        SettingsSection::Appearance => appearance::appearance_section(s, theme),
        SettingsSection::Workflow => workflow::workflow_section(s, theme),
        SettingsSection::Shortcuts => shortcuts::shortcuts_section(s, theme),
        SettingsSection::AiModels => models::ai_models_section(s, theme),
        SettingsSection::AgentMcp => mcp::agent_mcp_section(s, theme),
        SettingsSection::CliAndSkill => cli_security::cli_and_skill_section(s, theme),
        SettingsSection::Security => cli_security::security_section(s, theme),
    };

    let scroll_content = col().w_full().px(32.0).py(24.0).items_center().child(
        col()
            .w_full()
            .max_w(size::SETTINGS_CONTENT_MAX_W)
            .gap(space::SETTINGS_CARD_GAP)
            .pb(28.0)
            .child(content),
    );

    let scroll_viewport = col()
        .key("settings-scroll")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(size::SCROLL_FADE)
        .scroll_margin(size::SCROLL_FADE)
        .on_layout_tx(|_: &mut AppState, _, tx| tx.live_only())
        .child(scroll_content);

    row()
        .key("settings-workspace")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme.canvas_bg)
        .child(sidebar)
        .child(scroll_viewport.scroll_bar_styled(ScrollBarStyle::scroll_view(k)))
}

fn settings_sidebar(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let running = s.is_mcp_running();

    // Tactile Back to Darkroom pill with Esc keycap
    let back_btn = theme
        .apply_elevated_pill(
            row()
                .key("settings-back-btn")
                .role("button")
                .label("Back to Darkroom")
                .help("Return to the photo workspace (Esc)")
                .focusable(true)
                .press_scale(0.98)
                .w_full()
                .h(34.0)
                .px(11.0)
                .items_center()
                .justify_between()
                .hover(theme.recessed_hover)
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            icon(&icons::ARROW_LEFT, size::ICON_SM)
                                .color(theme.ink)
                                .a11y_hidden(),
                        )
                        .child(
                            text("Back to Darkroom")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        ),
                )
                .child(StudioKeycap::new("Esc").compact(true).build(theme))
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    s.set_show_settings_tx(false, tx);
                }),
            theme.control_radius,
        )
        .mark(MARK_PILL);

    // Instant jump search input
    let query = s.settings_search.text.trim().to_ascii_lowercase();
    let has_query = !s.settings_search.text.is_empty();

    let mut search_field = studio_text_field(theme, "settings-sidebar-search")
        .child(
            icon(&icons::MAGNIFYING_GLASS, size::ICON_SM)
                .color(theme.ink_faint)
                .a11y_hidden(),
        )
        .child(
            text_input(&s.settings_search, ty::control_label(k))
                .key("settings-sidebar-search-input")
                .role("searchbox")
                .label("Search settings")
                .single_line()
                .truncate_fade()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .color(theme.ink)
                .placeholder("Search settings…", theme.ink_faint)
                .caret(theme.ink, theme.accent_ring)
                .on_edit(|s: &mut AppState| &mut s.settings_search),
        );
    if has_query {
        search_field = search_field.child(
            StudioIconButton::new(&icons::CLOSE, "Clear settings search")
                .key("settings-search-clear")
                .size_pt(18.0, size::ICON_XS)
                .on_press(|s| {
                    s.settings_search = TextEdit::new("");
                })
                .build(theme),
        );
    }

    // Live indicator metrics for sidebar pills/dots
    let custom_shortcuts_count = ShortcutAction::ALL
        .into_iter()
        .filter(|&a| s.shortcuts.is_customized(a))
        .count();

    let installed_onnx_count = ModelId::ALL
        .into_iter()
        .filter(|&id| {
            s.ai_model_statuses
                .iter()
                .find(|st| st.id == id)
                .map_or_else(
                    || {
                        darkrune_core::inspect_model_status(id, &s.ai_model_config)
                            .state
                            .is_installed()
                    },
                    |st| st.state.is_installed(),
                )
        })
        .count();
    let ready_models =
        usize::from(s.ai_engine_summary.apple_vision_available) + installed_onnx_count;
    let total_models = 1 + ModelId::ALL.len();

    let accent_dot = el()
        .size(9.0, 9.0)
        .radius(radius::circle(9.0))
        .continuous_corners()
        .fill(StudioTheme::accent_swatch_color(
            s.appearance.accent,
            theme.dark,
        ))
        .border(border::HAIRLINE, theme.swatch_rim)
        .mark(MARK_FLAT)
        .a11y_hidden();

    let hot_dot = if s.hot_folder_watcher.is_some() {
        Some(status_dot(theme, true))
    } else {
        None
    };

    let shortcuts_badge = if custom_shortcuts_count > 0 {
        Some(
            StudioBadge::new(format!("{custom_shortcuts_count}"))
                .tone(StudioBadgeTone::Warning)
                .mono(true)
                .build(theme),
        )
    } else {
        None
    };

    let models_badge = StudioBadge::new(format!("{ready_models}/{total_models}"))
        .tone(StudioBadgeTone::Neutral)
        .mono(true)
        .build(theme);

    let appearance_icon: &'static Icon = if theme.dark { &ICON_MOON } else { &ICON_SUN };

    let nav_item =
        |sec: SettingsSection, label: &'static str, ic: &'static Icon, trailing: Option<El>| {
            let active = s.settings_section == sec;
            let fg = if active { theme.ink } else { theme.ink_muted };
            let ic_col = if active {
                theme.accent
            } else {
                theme.ink_muted
            };

            let mut content = row()
                .w_full()
                .h_full()
                .px(10.0)
                .items_center()
                .justify_between()
                .gap(space::SM)
                .child(
                    row()
                        .items_center()
                        .gap(space::ROW_GAP)
                        .min_w(0.0)
                        .shrink()
                        .child(icon(ic, size::ICON_MD).color(ic_col).a11y_hidden())
                        .child(
                            text(label)
                                .font(if active {
                                    ty::control_label_medium(k)
                                } else {
                                    ty::control_label(k)
                                })
                                .color(fg)
                                .truncate_fade(),
                        ),
                );
            if let Some(tr) = trailing {
                content = content.child(tr);
            }

            let mut btn = el()
                .key(format!("settings-nav-{label}"))
                .role("tab")
                .label(label)
                .checked(active)
                .focusable(true)
                .press_scale(0.985)
                .w_full()
                .h(34.0)
                .radius(theme.pill_radius)
                .continuous_corners();

            if !active {
                btn = btn
                    .hover(theme.recessed_hover.alpha(0.75))
                    .mark(MARK_CONTROL);
            }
            if active {
                let sliding_pill = theme
                    .apply_elevated_pill(
                        el().key(format!("settings-nav-pill-{label}"))
                            .matched("settings-nav-pill")
                            .matched_in_place()
                            .matched_motion(Spring::new(0.22, 0.06))
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .a11y_hidden(),
                        theme.pill_radius,
                    )
                    .mark(MARK_PILL);
                btn = btn.child(sliding_pill);
            }

            btn.child(content)
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    s.settings_section = sec;
                    if sec != SettingsSection::Shortcuts {
                        s.recording_shortcut = None;
                        s.recording_shortcut_error = None;
                    }
                    s.dismiss_hovered_info();
                })
        };

    let mut sidebar = col()
        .key("settings-sidebar")
        .w(size::SETTINGS_SIDEBAR_W)
        .h_full()
        .px(12.0)
        .py(12.0)
        .gap(12.0)
        .fill(theme.chrome_bg)
        .border_sides(
            [border::NONE, border::HAIRLINE, border::NONE, border::NONE],
            theme.divider,
        )
        .child(back_btn)
        .child(search_field);

    // Instant clickable jump search results
    if !query.is_empty() {
        let matches: Vec<&SearchEntry> = SEARCH_INDEX
            .iter()
            .filter(|e| {
                e.title.to_ascii_lowercase().contains(&query)
                    || e.section_label.to_ascii_lowercase().contains(&query)
                    || e.keywords.contains(&query)
            })
            .take(6)
            .collect();

        let mut results_card = studio_card_padded(theme, "settings-search-results", 6.0).gap(2.0);
        if matches.is_empty() {
            results_card = results_card.child(
                row().w_full().px(8.0).py(6.0).child(
                    text("No matching settings")
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                ),
            );
        } else {
            for (idx, entry) in matches.into_iter().enumerate() {
                let target_sec = entry.section;
                results_card = results_card.child(
                    col()
                        .key(format!("settings-search-hit-{idx}"))
                        .role("button")
                        .label(entry.title)
                        .focusable(true)
                        .press_scale(0.985)
                        .w_full()
                        .px(8.0)
                        .py(6.0)
                        .gap(1.0)
                        .radius(theme.thumb_radius)
                        .continuous_corners()
                        .hover(theme.recessed_hover)
                        .mark(MARK_CONTROL)
                        .child(
                            text(entry.title)
                                .font(ty::control_label(k))
                                .color(theme.ink)
                                .truncate_fade(),
                        )
                        .child(
                            text(entry.section_label)
                                .font(ty::caption(k))
                                .color(theme.ink_faint),
                        )
                        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                            if s.appearance.haptics {
                                tx.haptic(Haptic::Selection);
                            }
                            s.settings_section = target_sec;
                            if target_sec != SettingsSection::Shortcuts {
                                s.recording_shortcut = None;
                                s.recording_shortcut_error = None;
                            }
                            s.settings_search = TextEdit::new("");
                            s.dismiss_hovered_info();
                        }),
                );
            }
        }
        sidebar = sidebar.child(results_card);
    }

    let studio_group = col()
        .w_full()
        .gap(3.0)
        .child(
            row().px(10.0).pb(2.0).child(
                text("Studio")
                    .font(ty::group_label(k))
                    .color(theme.ink_faint),
            ),
        )
        .child(nav_item(
            SettingsSection::Appearance,
            "Appearance & UI",
            appearance_icon,
            Some(accent_dot),
        ))
        .child(nav_item(
            SettingsSection::Workflow,
            "Workflow & Capture",
            &icons::PHOTO,
            hot_dot,
        ))
        .child(nav_item(
            SettingsSection::Shortcuts,
            "Shortcuts",
            &icons::GRID_PLUS,
            shortcuts_badge,
        ));

    let system_group = col()
        .w_full()
        .gap(3.0)
        .child(
            row().px(10.0).pb(2.0).child(
                text("Agents & System")
                    .font(ty::group_label(k))
                    .color(theme.ink_faint),
            ),
        )
        .child(nav_item(
            SettingsSection::AiModels,
            "AI Models",
            &icons::BRAIN,
            Some(models_badge),
        ))
        .child(nav_item(
            SettingsSection::AgentMcp,
            "Local MCP Server",
            &icons::MCP,
            Some(status_dot(theme, running)),
        ))
        .child(nav_item(
            SettingsSection::CliAndSkill,
            "CLI & Agent Skill",
            &icons::TERMINAL,
            None,
        ))
        .child(nav_item(
            SettingsSection::Security,
            "Security & Storage",
            &icons::LOCK,
            None,
        ));

    sidebar
        .child(
            col()
                .role("tablist")
                .label("Settings sections")
                .w_full()
                .gap(14.0)
                .child(studio_group)
                .child(system_group),
        )
        .child(el().grow(1.0))
        .child(studio_hairline(theme))
        .child(
            col()
                .px(8.0)
                .gap(2.0)
                .child(
                    text("Darkrune")
                        .font(ty::group_label(k))
                        .color(theme.ink_muted),
                )
                .child(if running {
                    text(format!("MCP 127.0.0.1:{}", s.mcp_settings.port))
                        .font(ty::code_inline(k))
                        .color(theme.ink_faint)
                } else {
                    text("Local-first · Originals protected")
                        .font(ty::caption(k))
                        .color(theme.ink_faint)
                }),
        )
}

/// Standard Settings card container with unified `space::SETTINGS_CARD_PAD` (`18pt`) padding.
pub(crate) fn settings_card(theme: &StudioTheme, key: impl Into<String>) -> El {
    studio_card_padded(theme, key, space::SETTINGS_CARD_PAD)
}

/// Clean inner recessed container inside a Settings card without box-in-box double borders.
pub(crate) fn soft_recessed_surface(theme: &StudioTheme, base: El) -> El {
    let styled = base
        .radius(theme.control_radius)
        .continuous_corners()
        .clip_rounded(theme.control_radius)
        .fill(theme.recessed_bg)
        .mark(MARK_FLAT);
    if theme.cfg.card_surface == CardSurface::Outline {
        styled.border(border::HAIRLINE, theme.border)
    } else {
        styled
    }
}

/// Refined active stroke for visual radio cards (avoids heavy black wireframes in Light Graphite).
pub(crate) fn active_option_border(theme: &StudioTheme) -> (f32, Color) {
    let color = match (theme.cfg.accent, theme.dark) {
        (AccentPreset::Graphite, false) => theme.ink.alpha(0.38),
        (AccentPreset::Graphite, true) => theme.accent.alpha(0.60),
        _ => theme.accent.alpha(0.85),
    };
    (1.25, color)
}

/// Consistent section header at the top of every Settings page.
pub(crate) fn section_header(
    theme: &StudioTheme,
    title: &'static str,
    subtitle: &'static str,
    trailing: Option<El>,
) -> El {
    let k = &theme.kit;

    let mut header = row()
        .w_full()
        .pb(6.0)
        .items_end()
        .justify_between()
        .gap(space::SETTINGS_CARD_GAP)
        .child(
            col()
                .gap(4.0)
                .min_w(0.0)
                .shrink()
                .child(text(title).font(ty::page_title(k)).color(theme.ink))
                .child(
                    text(subtitle)
                        .font(ty::dialog_body(k))
                        .color(theme.ink_muted)
                        .wrap(),
                ),
        );

    if let Some(right) = trailing {
        header = header.child(right);
    }
    header
}

/// Concise single-line Settings row with trailing `ⓘ` hover info badge and right-aligned control.
pub(crate) fn settings_row(
    theme: &StudioTheme,
    label: &'static str,
    tip: InfoTip,
    hovered_info: Option<InfoTip>,
    trailing: El,
) -> El {
    let k = &theme.kit;
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::CARD_GAP)
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    text(label)
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
                .child(info_badge(
                    k,
                    tip,
                    hovered_info.is_some_and(|h| h.title == tip.title),
                )),
        )
        .child(trailing)
}

/// Dual Light/Dark recessed monospace code block (`IBM Plex Mono`).
pub(crate) fn recessed_code_block(theme: &StudioTheme, code: &str) -> El {
    let k = &theme.kit;
    let block = col()
        .w_full()
        .px(space::SETTINGS_CARD_PAD)
        .py(space::XL)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.code_bg)
        .mark(MARK_FLAT)
        .child(text(code).font(ty::code_block(k)).color(theme.ink));
    if theme.cfg.card_surface == CardSurface::Outline {
        block.border(border::HAIRLINE, theme.border)
    } else {
        block
    }
}

pub(crate) fn status_dot(theme: &StudioTheme, active: bool) -> El {
    let col: Color = if active { theme.green } else { theme.ink_faint };
    el().w(size::STATUS_DOT)
        .h(size::STATUS_DOT)
        .radius(radius::circle(size::STATUS_DOT))
        .continuous_corners()
        .fill(col)
        .mark(MARK_FLAT)
        .a11y_hidden()
}

pub(crate) fn resolve_dr_binary_display() -> String {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("dr");
        if sibling.exists() {
            return sibling.display().to_string();
        }
    }
    "dr".to_owned()
}
