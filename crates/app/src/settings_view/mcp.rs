//! Settings Section 5 (`Local MCP Server`).

use darkrune_mcp::{MCP_PROTOCOL_LATEST, McpSettings};
use rune::{El, Haptic, col, el, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, McpClientGuide};
use crate::tokens::{border, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSwitch, StudioTheme, studio_card, studio_disclosure_row,
    studio_hairline,
};
use crate::widgets::info_badge;

use super::{recessed_code_block, resolve_dr_binary_display, section_header};

const PORT_PRESETS: [u16; 3] = [37420, 37421, 38080];

pub(super) fn agent_mcp_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let running = s.is_mcp_running();
    let endpoint = s.mcp_settings.endpoint_url();
    let param_count = darkrune_core::all_param_descriptors().len();

    let status_pill = StudioBadge::new(if running {
        format!("Running · 127.0.0.1:{}", s.mcp_settings.port)
    } else {
        "Stopped".to_owned()
    })
    .tone(if running {
        StudioBadgeTone::Success
    } else {
        StudioBadgeTone::Neutral
    })
    .dot(true)
    .mono(true)
    .build(theme);

    let header = section_header(
        theme,
        "Local MCP Server",
        "Loopback Streamable HTTP bridge so coding and photo agents edit non-destructively with ⌘Z undo.",
        Some(status_pill),
    );

    let mcp_tip = InfoTip {
        title: "Local MCP Server (2025-11-25)",
        shortcut: Some("⌘,"),
        description: "Exposes Darkrune over Streamable HTTP on 127.0.0.1 so AI agents can inspect, analyze, preview, and non-destructively edit photos on your behalf.",
        cli_key: "dr mcp --http --port 37420  ·  127.0.0.1 loopback only",
        tier: "Settings · MCP",
    };

    let live_tip = InfoTip {
        title: "Allow Live Canvas Edits",
        shortcut: Some("⌘Z"),
        description: "Allows connected AI agents to update the live open darkroom viewport in real time. Every agent edit pushes cleanly onto your ⌘Z undo stack.",
        cli_key: "settings.json → allow_live_canvas_edits",
        tier: "Settings · Safety",
    };

    let endpoint_tip = InfoTip {
        title: "Loopback Port & Origin Guard",
        shortcut: None,
        description: "Bound exclusively to 127.0.0.1 loopback with strict RFC 6454 Origin & Host header validation.",
        cli_key: "http://127.0.0.1:<port>/mcp  ·  settings.json → port",
        tier: "Settings · Network",
    };

    // Clickable copyable endpoint URL button
    let endpoint_for_copy = endpoint.clone();
    let url_copied = s.mcp_copied_tag.as_deref() == Some("url");
    let mut copy_url_btn = row()
        .key("settings-mcp-copy-url")
        .role("button")
        .label(format!("Copy MCP endpoint {endpoint}"))
        .help("Click to copy local MCP endpoint URL")
        .focusable(true)
        .press_scale(0.98)
        .items_center()
        .gap(space::SM)
        .px(6.0)
        .py(2.0)
        .radius(theme.thumb_radius)
        .hover(theme.recessed_hover)
        .child(
            text(endpoint)
                .font(ty::mono_compact(k))
                .color(theme.ink_muted),
        )
        .child(
            icon(
                if url_copied {
                    &icons::CIRCLE_CHECK
                } else {
                    &icons::COPY
                },
                size::ICON_XS,
            )
            .color(if url_copied {
                theme.green
            } else {
                theme.ink_faint
            })
            .a11y_hidden(),
        );
    if url_copied {
        copy_url_btn =
            copy_url_btn.child(text("Copied!").font(ty::mono_micro(k)).color(theme.green));
    }
    let copy_url_btn = copy_url_btn.on_press_tx(move |s: &mut AppState, tx| {
        tx.copy(endpoint_for_copy.clone());
        if s.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        s.mcp_copied_tag = Some("url".to_owned());
        s.status_message = Some(format!("Copied MCP endpoint {endpoint_for_copy}"));
    });

    let master_switch = StudioSwitch::new(
        "settings-mcp-master-switch",
        "Toggle Local MCP Server",
        running,
    )
    .on_toggle(|s, tx| s.toggle_mcp_server_tx(tx))
    .build(theme);

    let live_switch = StudioSwitch::new(
        "settings-mcp-live-switch",
        "Allow agents to edit live open canvas",
        s.mcp_settings.allow_live_canvas_edits,
    )
    .on_toggle(|s, tx| s.toggle_mcp_live_edits_tx(tx))
    .build(theme);

    let port_seg = StudioSegmented::new(
        "settings-mcp-port-seg",
        s.mcp_settings.port,
        vec![
            StudioSegment::new(PORT_PRESETS[0], "37420"),
            StudioSegment::new(PORT_PRESETS[1], "37421"),
            StudioSegment::new(PORT_PRESETS[2], "38080"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Local MCP loopback port")
    .on_select(|s, port, tx| s.set_mcp_port_tx(port, tx))
    .build(theme);

    let activity_label = match &s.mcp_last_activity {
        Some(last) => format!("{} tool call(s) · Last: {last}", s.mcp_request_count),
        None => format!(
            "{} tool call(s) · {MCP_PROTOCOL_LATEST} · {} tools · {param_count} synced params",
            s.mcp_request_count,
            darkrune_mcp::tool_definitions().len()
        ),
    };

    // Card 1: Hero Status & Controls
    let mut hero_card = studio_card(theme, "settings-mcp-master").child(
        row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(space::CARD_GAP)
            .child(
                row()
                    .items_center()
                    .gap(space::CARD_GAP)
                    .min_w(0.0)
                    .shrink()
                    .child(
                        el().size(36.0, 36.0)
                            .center()
                            .radius(theme.control_radius)
                            .continuous_corners()
                            .fill(theme.recessed_bg)
                            .border(border::HAIRLINE, theme.divider)
                            .child(
                                icon(&icons::MCP, size::ICON_LG)
                                    .color(theme.ink)
                                    .a11y_hidden(),
                            ),
                    )
                    .child(
                        col()
                            .gap(2.0)
                            .min_w(0.0)
                            .shrink()
                            .child(
                                row()
                                    .items_center()
                                    .gap(space::SM)
                                    .child(
                                        text("Streamable HTTP Bridge")
                                            .font(ty::control_label_medium(k))
                                            .color(theme.ink),
                                    )
                                    .child(info_badge(
                                        k,
                                        mcp_tip,
                                        s.hovered_info.is_some_and(|h| h.title == mcp_tip.title),
                                    )),
                            )
                            .child(copy_url_btn),
                    ),
            )
            .child(master_switch),
    );

    if let Some(err) = &s.mcp_error {
        hero_card = hero_card.child(
            row()
                .w_full()
                .px(space::MD)
                .py(space::SM)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.danger_bg)
                .border(border::HAIRLINE, theme.danger.alpha(0.45))
                .child(
                    text(format!("Server error: {err}"))
                        .font(ty::mono_compact(k))
                        .color(theme.danger)
                        .wrap(),
                ),
        );
    }

    hero_card = hero_card
        .child(studio_hairline(theme))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::CARD_GAP)
                .child(
                    col()
                        .gap(space::XXS)
                        .min_w(0.0)
                        .shrink()
                        .child(
                            row()
                                .items_center()
                                .gap(space::SM)
                                .child(
                                    text("Allow Live Canvas Edits")
                                        .font(ty::control_label_medium(k))
                                        .color(theme.ink),
                                )
                                .child(info_badge(
                                    k,
                                    live_tip,
                                    s.hovered_info.is_some_and(|h| h.title == live_tip.title),
                                )),
                        )
                        .child(
                            text("Agents update your live viewport directly; every change pushes onto ⌘Z undo.")
                                .font(ty::caption(k))
                                .color(theme.ink_muted),
                        ),
                )
                .child(live_switch),
        )
        .child(studio_hairline(theme))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::CARD_GAP)
                .child(
                    col()
                        .gap(space::XXS)
                        .min_w(0.0)
                        .shrink()
                        .child(
                            row()
                                .items_center()
                                .gap(space::SM)
                                .child(
                                    text("Loopback Port")
                                        .font(ty::control_label_medium(k))
                                        .color(theme.ink),
                                )
                                .child(info_badge(
                                    k,
                                    endpoint_tip,
                                    s.hovered_info
                                        .is_some_and(|h| h.title == endpoint_tip.title),
                                )),
                        )
                        .child(
                            text("Strictly bound to 127.0.0.1 with RFC 6454 Origin & Host guards.")
                                .font(ty::caption(k))
                                .color(theme.ink_muted),
                        ),
                )
                .child(el().w(224.0).child(port_seg)),
        )
        .child(studio_hairline(theme))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::ROW_GAP)
                .child(
                    text(activity_label)
                        .font(ty::mono_micro(k))
                        .color(theme.ink_muted)
                        .truncate_fade(),
                )
                .child(
                    StudioBadge::new("127.0.0.1 + Origin Guard")
                        .tone(StudioBadgeTone::Neutral)
                        .mono(true)
                        .build(theme),
                ),
        );

    // Card 2: Directly Visible Quick Connect + Collapsible Exposed MCP Tools (10)
    let client_seg = StudioSegmented::new(
        "settings-mcp-client-seg",
        s.mcp_client_guide,
        vec![
            StudioSegment::new(McpClientGuide::StreamableHttp, "Streamable HTTP"),
            StudioSegment::new(McpClientGuide::StdioCli, "Stdio (dr mcp)"),
            StudioSegment::new(McpClientGuide::SkillMd, "SKILL.md"),
        ],
    )
    .compact(true)
    .full_width(true)
    .as_tablist()
    .aria_label("Agent connection transport")
    .on_select(|s, guide, _tx| {
        s.mcp_client_guide = guide;
    })
    .build(theme);

    let dr_path = resolve_dr_binary_display();
    let (guide_title, snippet, copy_tag) = match s.mcp_client_guide {
        McpClientGuide::StreamableHttp => (
            "Antigravity, Claude Code, Cursor & Windsurf (Live GUI)",
            s.mcp_settings.http_client_snippet(),
            "http_cfg",
        ),
        McpClientGuide::StdioCli => (
            "Claude Desktop, Codex & Headless Agents (Stdio)",
            McpSettings::stdio_client_snippet(&dr_path),
            "stdio_cfg",
        ),
        McpClientGuide::SkillMd => (
            "Official Agent Skill Path (SKILL.md)",
            format!(
                "# Agent Skill Path\nskills/darkrune/SKILL.md\n\n# Verify CLI schema discovery:\n{dr_path} schema recipe"
            ),
            "skill_cfg",
        ),
    };

    let snippet_for_copy = snippet.clone();
    let is_copied = s.mcp_copied_tag.as_deref() == Some(copy_tag);
    let copy_cfg_btn = StudioButton::new(if is_copied { "Copied!" } else { "Copy Config" })
        .key("settings-mcp-copy-config")
        .variant(StudioButtonVariant::PrimaryCta)
        .compact(true)
        .icon(if is_copied {
            &icons::CIRCLE_CHECK
        } else {
            &icons::COPY
        })
        .on_press_tx(move |s: &mut AppState, tx| {
            tx.copy(snippet_for_copy.clone());
            s.mcp_copied_tag = Some(copy_tag.to_owned());
            s.status_message = Some("Copied MCP agent configuration to clipboard".to_owned());
        })
        .build(theme);

    let connect_tip = InfoTip {
        title: "Quick Connect AI Agents",
        shortcut: None,
        description: "Choose Streamable HTTP for live GUI editing with ⌘Z undo, Stdio (`dr mcp`) for headless automation, or point agents to `skills/darkrune/SKILL.md`.",
        cli_key: "skills/darkrune/SKILL.md  ·  dr mcp",
        tier: "Settings · Agents",
    };

    let mut connect_card = studio_card(theme, "settings-mcp-connect")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::ROW_GAP)
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            icon(&icons::LINK, size::ICON_MD)
                                .color(theme.ink)
                                .a11y_hidden(),
                        )
                        .child(
                            text("Quick Connect")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            connect_tip,
                            s.hovered_info.is_some_and(|h| h.title == connect_tip.title),
                        )),
                )
                .child(copy_cfg_btn),
        )
        .child(client_seg)
        .child(
            text(guide_title)
                .font(ty::caption(k))
                .color(theme.ink_muted),
        )
        .child(recessed_code_block(theme, &snippet))
        .child(studio_disclosure_row(
            theme,
            "settings-disc-tools",
            "Exposed MCP Tools (10)",
            s.settings_mcp_tools_open,
            0,
            10,
            |s| s.settings_mcp_tools_open = !s.settings_mcp_tools_open,
        ));

    if s.settings_mcp_tools_open {
        connect_card = connect_card.child(tool_grid_summary(theme));
    }

    col()
        .w_full()
        .gap(space::CARD_GAP)
        .child(header)
        .child(hero_card)
        .child(connect_card)
}

fn tool_grid_summary(theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let param_count = darkrune_core::all_param_descriptors().len();
    let schema_desc = format!("Read-only · {param_count} synced develop params");
    let items: [(&str, &str); 10] = [
        ("darkrune_get_schema", schema_desc.as_str()),
        (
            "darkrune_inspect_photo",
            "EXIF metadata, rating, flag, recipe diff",
        ),
        (
            "darkrune_analyze_photo",
            "DR, clipping %, Lab cast, skin guard",
        ),
        (
            "darkrune_edit_photo",
            "Non-destructive patch, preset blend, ⌘Z",
        ),
        (
            "darkrune_preview_photo",
            "Inline base64 JPEG preview + clip stats",
        ),
        (
            "darkrune_diff_photo",
            "Exact CIEDE2000 perceptual & clip delta",
        ),
        (
            "darkrune_cull_or_export",
            "Stars, flags, tags, watermark & export",
        ),
        (
            "darkrune_manage_workflow",
            "Variants, styles, profiles & clipboard",
        ),
        (
            "darkrune_edit_layers",
            "AI masks, heal, clone & gradient layers",
        ),
        (
            "darkrune_models",
            "Manage AI engines & SAM 2.1 / SAM 3 ONNX",
        ),
    ];

    let tool_tile = |name: &str, desc: &str| {
        col()
            .grow(1.0)
            .min_w(0.0)
            .px(10.0)
            .py(8.0)
            .gap(2.0)
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(theme.chrome_bg)
            .border(border::HAIRLINE, theme.divider)
            .child(
                text(name)
                    .font(ty::mono_compact(k))
                    .color(theme.ink)
                    .truncate_fade(),
            )
            .child(
                text(desc)
                    .font(ty::caption(k))
                    .color(theme.ink_muted)
                    .truncate_fade(),
            )
    };

    let mut grid = col().w_full().gap(space::SM);
    for pair in items.chunks(2) {
        let mut r = row().w_full().gap(space::SM);
        for &(name, desc) in pair {
            r = r.child(tool_tile(name, desc));
        }
        grid = grid.child(r);
    }
    grid
}
