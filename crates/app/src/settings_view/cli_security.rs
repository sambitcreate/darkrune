//! Settings Sections 6–7 (`CLI & Agent Skill` and `Security & Storage`).

use darkrune_mcp::McpSettings;
use rune::{El, col, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip};
use crate::tokens::{size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioTheme,
    studio_disclosure_row, studio_hairline,
};
use crate::widgets::info_badge;

use super::{
    recessed_code_block, resolve_dr_binary_display, section_header, settings_card, settings_row,
};

pub(super) fn cli_and_skill_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let dr_path = resolve_dr_binary_display();
    let param_count = darkrune_core::all_param_descriptors().len();
    let examples = format!(
        "# Discover all {param_count} GUI-synced develop parameters\n{dr_path} schema recipe\n\n# Analyze tone, Lab cast, skin tones & sharpness\n{dr_path} analyze ./shoot --ndjson\n\n# Apply preset blend + targeted nudges non-destructively\n{dr_path} edit photo.ARW --preset classic_chrome --mix 0.8 --set highlights=-0.35\n\n# Verify CIEDE2000 & highlight clipping guardrails\n{dr_path} diff photo.ARW --assert max_highlight_clip_pct=0.5\n\n# Run headless Streamable HTTP MCP from terminal\n{dr_path} mcp --http --port {}",
        s.mcp_settings.port
    );
    let copy_examples = examples.clone();
    let is_copied = s.mcp_copied_tag.as_deref() == Some("cli_ex");

    let header = section_header(
        theme,
        "CLI & Agent Skill",
        "1:1 parity between the 120 Hz Metal GUI, `dr` CLI, and local MCP server.",
        Some(
            StudioBadge::new(format!("{param_count} synced params"))
                .tone(StudioBadgeTone::Neutral)
                .mono(true)
                .build(theme),
        ),
    );

    let cli_tip = InfoTip {
        title: "1:1 GUI ↔ CLI ↔ MCP Parity",
        shortcut: None,
        description: "Every slider, preset, geometry option, and layer parameter is registered in `crates/core/src/registry.rs`, keeping GUI, `dr` CLI, and MCP strictly synchronized.",
        cli_key: "dr schema recipe  ·  dr cli search <query>",
        tier: "Settings · CLI",
    };

    let skill_tip = InfoTip {
        title: "Agent Skill Discovery",
        shortcut: None,
        description: "Point Antigravity, Claude Code, OpenCode, or Codex to `skills/darkrune/SKILL.md` for the full Analyze → Edit → Preview → CIEDE2000 Diff → Export loop.",
        cli_key: "skills/darkrune/SKILL.md",
        tier: "Settings · Skill",
    };

    let cli_card = settings_card(theme, "settings-cli-card")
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
                            icon(&icons::TERMINAL, size::ICON_MD)
                                .color(theme.ink)
                                .a11y_hidden(),
                        )
                        .child(
                            text("Headless CLI (dr)")
                                .font(ty::section_header(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            cli_tip,
                            s.hovered_info.is_some_and(|h| h.title == cli_tip.title),
                        )),
                )
                .child(
                    StudioButton::new(if is_copied {
                        "Copied!"
                    } else {
                        "Copy Commands"
                    })
                    .key("settings-cli-copy")
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .icon(if is_copied {
                        &icons::CIRCLE_CHECK
                    } else {
                        &icons::COPY
                    })
                    .on_press_tx(move |s: &mut AppState, tx| {
                        tx.copy(copy_examples.clone());
                        s.mcp_copied_tag = Some("cli_ex".to_owned());
                        s.status_message = Some("Copied CLI examples to clipboard".to_owned());
                    })
                    .build(theme),
                ),
        )
        .child(recessed_code_block(theme, &examples));

    let skill_card = settings_card(theme, "settings-skill-card")
        .child(
            text("Agent Skill & Binary")
                .font(ty::section_header(k))
                .color(theme.ink),
        )
        .child(studio_hairline(theme))
        .child(settings_row(
            theme,
            "Official Agent Skill Path",
            skill_tip,
            s.hovered_info,
            text("skills/darkrune/SKILL.md")
                .font(ty::code_inline(k))
                .color(theme.accent),
        ))
        .child(studio_hairline(theme))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::CARD_GAP)
                .child(
                    text("Resolved dr Binary")
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
                .child(
                    text(dr_path)
                        .font(ty::code_inline(k))
                        .color(theme.ink_muted)
                        .truncate_fade(),
                ),
        );

    col()
        .w_full()
        .gap(space::SETTINGS_CARD_GAP)
        .child(header)
        .child(cli_card)
        .child(skill_card)
}

// ============================================================================
// Section 7 — Security & Storage (`SettingsSection::Security`)
// ============================================================================

pub(super) fn security_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let config_path = McpSettings::config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "~/.config/darkrune/settings.json".to_owned());

    let header = section_header(
        theme,
        "Security & Storage",
        "Non-destructive file guarantees, loopback sandboxing, and unified settings persistence.",
        None,
    );

    let loopback_tip = InfoTip {
        title: "Loopback-Only Binding (127.0.0.1)",
        shortcut: None,
        description: "The embedded Streamable HTTP server binds exclusively to 127.0.0.1 and is never exposed to Wi-Fi, LAN, or external network interfaces.",
        cli_key: "crates/mcp/src/http.rs  ·  127.0.0.1 bind",
        tier: "Security · Network",
    };
    let origin_tip = InfoTip {
        title: "MCP 2025-11-25 Origin & Host Guard",
        shortcut: None,
        description: "Strict RFC 6454 Origin and Host header validation blocks DNS rebinding and cross-site requests immediately with 403 Forbidden.",
        cli_key: "MCP 2025-11-25  ·  /dev/urandom session tokens",
        tier: "Security · Auth",
    };
    let originals_tip = InfoTip {
        title: "Inviolable Originals & ⌘Z Undo",
        shortcut: Some("⌘Z"),
        description: "Source RAW/raster originals are never overwritten (`guard_not_source`, RAW extension blocklist, atomic temp-dotfile + sync_all + rename sidecars).",
        cli_key: "guard_not_source  ·  *.darkrune-edit.json atomic writes",
        tier: "Security · Storage",
    };

    let guarantee_row = |title: &'static str, subtitle: &'static str, tip: InfoTip, badge: El| {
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
                                text(title)
                                    .font(ty::control_label_medium(k))
                                    .color(theme.ink),
                            )
                            .child(info_badge(
                                k,
                                tip,
                                s.hovered_info.is_some_and(|h| h.title == tip.title),
                            )),
                    )
                    .child(text(subtitle).font(ty::caption(k)).color(theme.ink_muted)),
            )
            .child(badge)
    };

    let mut security_card = settings_card(theme, "settings-security-card")
        .child(
            text("Security Guarantees")
                .font(ty::section_header(k))
                .color(theme.ink),
        )
        .child(studio_hairline(theme))
        .child(guarantee_row(
            "Loopback-Only Binding",
            "Never exposed on Wi-Fi, LAN, or external network interfaces.",
            loopback_tip,
            StudioBadge::new("127.0.0.1")
                .tone(StudioBadgeTone::Success)
                .mono(true)
                .build(theme),
        ))
        .child(studio_hairline(theme))
        .child(guarantee_row(
            "Origin & Host Validation",
            "RFC 6454 DNS-rebinding guard, strict u16 port parsing & /dev/urandom session IDs.",
            origin_tip,
            StudioBadge::new("403 Strict")
                .tone(StudioBadgeTone::Neutral)
                .mono(true)
                .build(theme),
        ))
        .child(studio_hairline(theme))
        .child(guarantee_row(
            "Inviolable Originals",
            "RAW extension blocklist + atomic temp-dotfile → sync_all → rename sidecars.",
            originals_tip,
            StudioBadge::new("Atomic Write")
                .tone(StudioBadgeTone::Neutral)
                .mono(true)
                .build(theme),
        ))
        .child(studio_disclosure_row(
            theme,
            "settings-disc-settings-json",
            "Live Persisted settings.json Preview",
            s.settings_security_json_open,
            0,
            0,
            |s| s.settings_security_json_open = !s.settings_security_json_open,
        ));

    if s.settings_security_json_open {
        let live_json = s.persisted_settings().to_json_pretty();
        security_card = security_card.child(recessed_code_block(theme, &live_json));
    }

    let storage_card = settings_card(theme, "settings-storage-card").child(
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
                        icon(&icons::LOCK, size::ICON_SM)
                            .color(theme.ink_muted)
                            .a11y_hidden(),
                    )
                    .child(
                        text("Settings File")
                            .font(ty::section_header(k))
                            .color(theme.ink),
                    ),
            )
            .child(
                text(config_path)
                    .font(ty::code_inline(k))
                    .color(theme.ink_muted)
                    .truncate_fade(),
            ),
    );

    col()
        .w_full()
        .gap(space::SETTINGS_CARD_GAP)
        .child(header)
        .child(security_card)
        .child(storage_card)
}
