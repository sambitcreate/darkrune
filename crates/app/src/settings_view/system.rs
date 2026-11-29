//! Settings Sections 4–7: `AI Models`, `Local MCP Server`, `CLI & Agent Skill`,
//! and `Security & Storage`.

use rune::file_dialog::FileDialogOptions;
use rune::{El, Haptic, col, el, icon, row, text};
use rune_editor_core::{
    ModelId, ModelInstallState, ModelStatus, SegmentationEngine, auto_adjust::AutoTool,
    models_root_dir,
};
use rune_editor_mcp::{MCP_PROTOCOL_LATEST, McpSettings};
use rune_kit::Checkbox;
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, McpClientGuide, ModelDownloadPhase};
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSwitch, StudioTheme, studio_card, studio_card_padded,
    studio_disclosure_row, studio_hairline,
};
use crate::widgets::info_badge;

use super::{
    recessed_code_block, resolve_rd_binary_display, section_header, settings_row,
    with_disabled_cursor,
};

const PORT_PRESETS: [u16; 3] = [37420, 37421, 38080];

// ============================================================================
// Section 4 — AI Models (`SettingsSection::AiModels`)
// ============================================================================

pub(super) fn ai_models_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;

    let header = section_header(
        theme,
        "AI Models & Selection",
        "On-device neural segmentation backends for AI Subject, Sky, and Interactive Select (W).",
        Some(
            StudioBadge::new("512×512 Mask Atlas")
                .tone(StudioBadgeTone::Neutral)
                .mono(true)
                .build(theme),
        ),
    );

    let engine_tip = InfoTip {
        title: "AI Segmentation Engine",
        shortcut: Some("W"),
        description: "Controls which neural backend powers AI Subject, AI Background, and Interactive AI Select (W). Auto picks Apple Vision ANE for instant Subject/Bg and installed SAM 3 / SAM 2.1 for interactive clicks and boxes.",
        cli_key: "rd model status  ·  rd model use <engine>  ·  MCP: rune_models",
        tier: "Settings · AI Models",
    };

    // Card 1: Active Segmentation Engine (sliding StudioSegmented + effective-engine badge)
    let engine_seg = StudioSegmented::new(
        "settings-ai-engine-pills",
        s.ai_model_config.active_engine,
        SegmentationEngine::ALL
            .into_iter()
            .map(|engine| StudioSegment::new(engine, engine_short_label(engine)))
            .collect(),
    )
    .full_width(true)
    .aria_label("Active segmentation engine")
    .on_select(|s, engine, tx| s.set_ai_engine_tx(engine, tx))
    .build(theme);

    let engine_card = studio_card(theme, "settings-ai-engine-card")
        .child(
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
                            text("Active Segmentation Engine")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            engine_tip,
                            s.hovered_info.is_some_and(|h| h.title == engine_tip.title),
                        )),
                )
                .child(
                    StudioBadge::new(s.ai_effective_engine_readout())
                        .tone(
                            if s.ai_engine_summary.apple_vision_available
                                || !s.ai_engine_summary.installed_models.is_empty()
                            {
                                StudioBadgeTone::Success
                            } else {
                                StudioBadgeTone::Neutral
                            },
                        )
                        .mono(true)
                        .build(theme),
                ),
        )
        .child(engine_seg);

    // Card 2: Single grouped Models card (Apple Vision ANE + SAM 2.1 + SAM 3 Q4 + SAM 3 FP16 + integrated footer)
    let vision_ready = s.ai_engine_summary.apple_vision_available;
    let vision_badge = if vision_ready {
        StudioBadge::new("Ready · 0 MB")
            .tone(StudioBadgeTone::Success)
            .mono(true)
            .build(theme)
    } else {
        StudioBadge::new("Unavailable")
            .tone(StudioBadgeTone::Neutral)
            .mono(true)
            .build(theme)
    };

    let vision_tip = InfoTip {
        title: "Apple Vision ANE",
        shortcut: None,
        description: "Built-in macOS Neural Engine foreground instance segmentation (VNGenerateForegroundInstanceMaskRequest). Zero download, private on-device execution.",
        cli_key: "engine = apple_vision  ·  0 MB built-in",
        tier: "AI Models · Built-in",
    };

    let apple_vision_row = row()
        .key("settings-ai-model-apple-vision")
        .w_full()
        .px(space::CARD_PAD)
        .py(space::CARD_PAD)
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
                            text("Apple Vision ANE")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            vision_tip,
                            s.hovered_info.is_some_and(|h| h.title == vision_tip.title),
                        )),
                )
                .child(
                    text("Built-in · macOS 14+ · 0 MB · Instant Subject, Background & Instance Click")
                        .font(ty::caption(k))
                        .color(theme.ink_muted),
                )
                .child(
                    text(s.ai_engine_summary.apple_vision_label.as_str())
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint),
                ),
        )
        .child(vision_badge);

    let mut grouped_card = studio_card_padded(theme, "settings-ai-models-card", 0.0)
        .gap(0.0)
        .clip_rounded(theme.card_radius)
        .child(
            row()
                .w_full()
                .px(space::CARD_PAD)
                .py(11.0)
                .items_center()
                .justify_between()
                .child(
                    text("Installed & Downloadable Models")
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
                .child(
                    text("Private · 100% On-Device")
                        .font(ty::caption(k))
                        .color(theme.ink_muted),
                ),
        )
        .child(studio_hairline(theme))
        .child(apple_vision_row);

    for id in ModelId::ALL {
        let status = s
            .ai_model_statuses
            .iter()
            .find(|st| st.id == id)
            .cloned()
            .unwrap_or_else(|| rune_editor_core::inspect_model_status(id, &s.ai_model_config));
        grouped_card = grouped_card
            .child(studio_hairline(theme))
            .child(downloadable_model_row(s, theme, id, &status));
    }

    // Integrated Models Directory footer inside Card 2 (preserves key `settings-ai-footer-card`)
    let models_dir_display = models_root_dir().display().to_string();
    let footer_bar = row()
        .key("settings-ai-footer-card")
        .w_full()
        .px(space::CARD_PAD)
        .py(10.0)
        .items_center()
        .justify_between()
        .gap(space::CARD_GAP)
        .fill(theme.chrome_bg)
        .child(
            col()
                .gap(1.0)
                .min_w(0.0)
                .shrink()
                .child(
                    text("Models Directory")
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                )
                .child(
                    text(models_dir_display)
                        .font(ty::mono_micro(k))
                        .color(theme.ink_muted)
                        .truncate_fade(),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    StudioButton::new("Open Folder")
                        .key("settings-ai-open-folder")
                        .variant(StudioButtonVariant::Secondary)
                        .compact(true)
                        .icon(&icons::FOLDER)
                        .on_press_tx(|s: &mut AppState, tx| s.open_ai_models_folder_tx(tx))
                        .build(theme),
                )
                .child(
                    StudioButton::new("Refresh")
                        .key("settings-ai-refresh")
                        .variant(StudioButtonVariant::Secondary)
                        .compact(true)
                        .icon(&icons::OUTLINE_RESET)
                        .on_press_tx(|s: &mut AppState, tx| s.refresh_ai_models_tx(tx))
                        .build(theme),
                ),
        );

    grouped_card = grouped_card.child(studio_hairline(theme)).child(footer_bar);

    col()
        .w_full()
        .gap(space::CARD_GAP)
        .child(header)
        .child(engine_card)
        .child(grouped_card)
}

fn downloadable_model_row(
    s: &AppState,
    theme: &StudioTheme,
    id: ModelId,
    status: &ModelStatus,
) -> El {
    let k = &theme.kit;
    let spec = id.spec();
    let job = s.model_download_job(id);
    let license_ok = s.is_ai_license_checked(id);

    let (row_key, title, meta_line, tip) = match id {
        ModelId::Sam21HieraTinyFp16 => (
            "settings-ai-model-sam21",
            "SAM 2.1 Hiera-Tiny (FP16)",
            "~78 MB · Apache-2.0 · Fast interactive click & box segmentation on CoreML / CPU",
            InfoTip {
                title: "SAM 2.1 Hiera-Tiny (FP16)",
                shortcut: None,
                description: "Compact Meta SAM 2.1 ONNX model (~78 MB, Apache-2.0). Caches image embeddings per photo for responsive interactive point & bounding-box masks.",
                cli_key: "rd model setup sam2.1-hiera-tiny",
                tier: "AI Models · ONNX",
            },
        ),
        ModelId::Sam3TrackerQ4f16 => (
            "settings-ai-model-sam3-q4f16",
            "SAM 3 Tracker (Q4F16)",
            "~302 MB · Meta SAM License · Quantized 4-bit/FP16 precision edges & fine hair",
            InfoTip {
                title: "SAM 3 Tracker (Q4F16)",
                shortcut: None,
                description: "Quantized Meta SAM 3 Tracker ONNX (~302 MB). Balanced memory footprint with high-accuracy promptable masks. Requires Meta SAM License acceptance.",
                cli_key: "rd model setup sam3-tracker-q4f16 --accept-license",
                tier: "AI Models · ONNX",
            },
        ),
        ModelId::Sam3TrackerFp16 => (
            "settings-ai-model-sam3-fp16",
            "SAM 3 Tracker (FP16)",
            "~947 MB · Meta SAM License · Full FP16 studio precision for complex masks",
            InfoTip {
                title: "SAM 3 Tracker (FP16)",
                shortcut: None,
                description: "Full-precision FP16 Meta SAM 3 Tracker ONNX (~947 MB) for maximum boundary fidelity on complex subjects. Requires Meta SAM License acceptance.",
                cli_key: "rd model setup sam3-tracker-fp16 --accept-license",
                tier: "AI Models · ONNX",
            },
        ),
    };

    let active_dl = match job.as_ref().map(|j| &j.phase) {
        Some(ModelDownloadPhase::Downloading {
            fraction,
            file_index,
            total_files,
            file_name,
            bytes_downloaded,
            total_bytes,
            status: dl_status,
        }) => Some((
            *fraction,
            *file_index,
            *total_files,
            file_name.clone(),
            *bytes_downloaded,
            *total_bytes,
            dl_status.clone(),
        )),
        _ => None,
    };

    let job_error = match job.as_ref().map(|j| &j.phase) {
        Some(ModelDownloadPhase::Error(msg)) => Some(msg.clone()),
        _ => None,
    };

    let state_badge = if let Some((frac, ..)) = &active_dl {
        let pct = (frac * 100.0).round().clamp(0.0, 100.0) as u32;
        StudioBadge::new(format!("Downloading {pct}%"))
            .tone(StudioBadgeTone::Accent)
            .mono(true)
            .build(theme)
    } else if job_error.is_some() {
        StudioBadge::new("Error")
            .tone(StudioBadgeTone::Danger)
            .mono(true)
            .build(theme)
    } else {
        match status.state {
            ModelInstallState::Installed { total_bytes } => {
                StudioBadge::new(format!("Ready · {}", format_mb(total_bytes)))
                    .tone(StudioBadgeTone::Success)
                    .mono(true)
                    .build(theme)
            }
            ModelInstallState::Partial { bytes_present } => {
                StudioBadge::new(format!("Partial · {}", format_mb(bytes_present)))
                    .tone(StudioBadgeTone::Warning)
                    .mono(true)
                    .build(theme)
            }
            ModelInstallState::NotInstalled => StudioBadge::new("Not Downloaded")
                .tone(StudioBadgeTone::Neutral)
                .mono(true)
                .build(theme),
        }
    };

    let is_downloading = active_dl.is_some();
    let is_installed = status.state.is_installed();
    let is_partial = status.state.is_partial();
    let can_acquire = !spec.requires_license_acceptance || license_ok;

    // Inline right-side status + actions cluster
    let mut actions = row().items_center().gap(space::SM).child(state_badge);

    if is_downloading {
        let cancelling = job
            .as_ref()
            .is_some_and(crate::state::ModelDownloadJob::is_cancel_requested);
        let cancel_btn = StudioButton::new(if cancelling {
            "Cancelling…"
        } else {
            "Cancel"
        })
        .variant(StudioButtonVariant::Danger)
        .compact(true)
        .icon(&icons::CLOSE)
        .disabled(cancelling)
        .on_press_tx(move |s: &mut AppState, tx| s.cancel_model_download_tx(id, tx))
        .build(theme);
        actions = actions.child(with_disabled_cursor(cancel_btn, cancelling));
    } else {
        if !is_installed {
            let dl_label = if is_partial { "Resume" } else { "Download" };
            let dl_btn = StudioButton::new(dl_label)
                .variant(StudioButtonVariant::PrimaryCta)
                .compact(true)
                .icon(&icons::DOWNLOAD)
                .disabled(!can_acquire)
                .help(if can_acquire {
                    "Download ONNX weights directly from Hugging Face over HTTPS"
                } else {
                    "Accept the Meta SAM License below before downloading"
                })
                .on_press_tx(move |s: &mut AppState, tx| s.start_model_download_tx(id, tx))
                .build(theme);
            actions = actions.child(with_disabled_cursor(dl_btn, !can_acquire));
        }

        let import_title = format!(
            "Select local folder containing {} ONNX files",
            id.display_name()
        );
        let import_btn = StudioButton::new("Import…")
            .variant(StudioButtonVariant::Secondary)
            .compact(true)
            .icon(&icons::FOLDER)
            .disabled(!can_acquire)
            .help("Install model offline from a local directory containing the ONNX files")
            .on_press_tx(move |_: &mut AppState, tx| {
                let options = FileDialogOptions {
                    title: import_title.clone(),
                    ..Default::default()
                };
                tx.open_folder(options, move |s: &mut AppState, result, tx| match result {
                    Ok(Some(dir)) => s.import_model_from_local_dir_tx(id, dir, tx),
                    Ok(None) => {}
                    Err(err) => {
                        s.status_message = Some(format!("Folder picker error: {err}"));
                    }
                });
            })
            .build(theme);
        actions = actions.child(with_disabled_cursor(import_btn, !can_acquire));

        if is_installed || is_partial {
            actions = actions.child(
                StudioButton::new("Remove")
                    .variant(StudioButtonVariant::Ghost)
                    .compact(true)
                    .help("Delete local ONNX weights for this model")
                    .on_press_tx(move |s: &mut AppState, tx| s.remove_ai_model_tx(id, tx))
                    .build(theme),
            );
        }
    }

    let mut row_col = col()
        .key(row_key)
        .w_full()
        .px(space::CARD_PAD)
        .py(space::CARD_PAD)
        .gap(space::ROW_GAP)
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
                        .child(
                            text(meta_line)
                                .font(ty::caption(k))
                                .color(theme.ink_muted)
                                .truncate_fade(),
                        )
                        .child(
                            text(spec.hf_repo)
                                .font(ty::mono_micro(k))
                                .color(theme.ink_faint)
                                .truncate_fade(),
                        ),
                )
                .child(actions),
        );

    // Inline Meta SAM License acceptance bar
    if spec.requires_license_acceptance && !is_installed {
        row_col = row_col.child(
            row()
                .w_full()
                .px(space::MD)
                .py(space::XS)
                .items_center()
                .justify_between()
                .gap(space::ROW_GAP)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.recessed_bg)
                .border(
                    border::HAIRLINE,
                    if license_ok {
                        theme.green.alpha(0.55)
                    } else {
                        theme.border_strong
                    },
                )
                .child(
                    Checkbox::new(license_ok)
                        .label(format!(
                            "Accept {} to enable download or local import",
                            spec.license
                        ))
                        .on_toggle(move |s: &mut AppState| {
                            s.toggle_ai_license_acceptance(id);
                        })
                        .build(k),
                )
                .child(
                    text("facebookresearch/sam3")
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint),
                ),
        );
    }

    // Live download progress bar
    if let Some((frac, file_idx, total_files, file_name, bytes_dl, total_bytes, dl_status)) =
        &active_dl
    {
        let clamped_frac = frac.clamp(0.0, 1.0);
        let pct = (clamped_frac * 100.0).round();
        let mut progress_track = row()
            .w_full()
            .h(6.0)
            .radius(radius::circle(6.0))
            .fill(theme.track_bg)
            .clip_rounded(radius::circle(6.0));
        if clamped_frac > 0.001 {
            progress_track = progress_track.child(
                el().h(6.0)
                    .grow(clamped_frac)
                    .min_w(0.0)
                    .radius(radius::circle(6.0))
                    .fill(theme.accent)
                    .a11y_hidden(),
            );
        }
        if 1.0 - clamped_frac > 0.001 {
            progress_track = progress_track.child(
                el().h(6.0)
                    .grow(1.0 - clamped_frac)
                    .min_w(0.0)
                    .a11y_hidden(),
            );
        }
        row_col = row_col.child(
            col()
                .w_full()
                .gap(space::XS)
                .padding(space::MD)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.recessed_bg)
                .border(border::HAIRLINE, theme.divider)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            text(format!(
                                "{dl_status} ({}/{})",
                                file_idx + 1,
                                (*total_files).max(1)
                            ))
                            .font(ty::mono_micro(k))
                            .color(theme.ink)
                            .truncate_fade(),
                        )
                        .child(
                            text(format!(
                                "{} / {} · {pct:.0}%",
                                format_mb(*bytes_dl),
                                format_mb(*total_bytes)
                            ))
                            .font(ty::mono_micro(k))
                            .color(theme.accent),
                        ),
                )
                .child(progress_track)
                .child(
                    text(file_name.as_str())
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint)
                        .truncate_fade(),
                ),
        );
    }

    // Error banner
    if let Some(err) = job_error {
        row_col = row_col.child(
            row()
                .w_full()
                .px(space::MD)
                .py(space::SM)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.danger_bg)
                .border(border::HAIRLINE, theme.danger.alpha(0.45))
                .child(text(err).font(ty::mono_micro(k)).color(theme.danger).wrap()),
        );
    }

    row_col
}

// ============================================================================
// Section 5 — Local MCP Server (`SettingsSection::AgentMcp`)
// ============================================================================

pub(super) fn agent_mcp_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let running = s.is_mcp_running();
    let endpoint = s.mcp_settings.endpoint_url();
    let param_count = rune_editor_core::all_param_descriptors().len();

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
        description: "Exposes Rune Darkroom over Streamable HTTP on 127.0.0.1 so AI agents can inspect, analyze, preview, and non-destructively edit photos on your behalf.",
        cli_key: "rd mcp --http --port 37420  ·  127.0.0.1 loopback only",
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
            rune_editor_mcp::tool_definitions().len()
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
            StudioSegment::new(McpClientGuide::StdioCli, "Stdio (rd mcp)"),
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

    let rd_path = resolve_rd_binary_display();
    let (guide_title, snippet, copy_tag) = match s.mcp_client_guide {
        McpClientGuide::StreamableHttp => (
            "Antigravity, Claude Code, Cursor & Windsurf (Live GUI)",
            s.mcp_settings.http_client_snippet(),
            "http_cfg",
        ),
        McpClientGuide::StdioCli => (
            "Claude Desktop, Codex & Headless Agents (Stdio)",
            McpSettings::stdio_client_snippet(&rd_path),
            "stdio_cfg",
        ),
        McpClientGuide::SkillMd => (
            "Official Agent Skill Path (SKILL.md)",
            format!(
                "# Agent Skill Path\nskills/rune-darkroom/SKILL.md\n\n# Verify CLI schema discovery:\n{rd_path} schema recipe"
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
        description: "Choose Streamable HTTP for live GUI editing with ⌘Z undo, Stdio (`rd mcp`) for headless automation, or point agents to `skills/rune-darkroom/SKILL.md`.",
        cli_key: "skills/rune-darkroom/SKILL.md  ·  rd mcp",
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
    let param_count = rune_editor_core::all_param_descriptors().len();
    let schema_desc = format!("Read-only · {param_count} synced develop params");
    let items: [(&str, &str); 10] = [
        ("rune_get_schema", schema_desc.as_str()),
        (
            "rune_inspect_photo",
            "EXIF metadata, rating, flag, recipe diff",
        ),
        ("rune_analyze_photo", "DR, clipping %, Lab cast, skin guard"),
        ("rune_edit_photo", "Non-destructive patch, preset blend, ⌘Z"),
        (
            "rune_preview_photo",
            "Inline base64 JPEG preview + clip stats",
        ),
        ("rune_diff_photo", "Exact CIEDE2000 perceptual & clip delta"),
        (
            "rune_cull_or_export",
            "Stars, flags, tags, watermark & export",
        ),
        (
            "rune_manage_workflow",
            "Variants, styles, profiles & clipboard",
        ),
        (
            "rune_edit_layers",
            "AI masks, heal, clone & gradient layers",
        ),
        ("rune_models", "Manage AI engines & SAM 2.1 / SAM 3 ONNX"),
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

// ============================================================================
// Section 6 — CLI & Agent Skill (`SettingsSection::CliAndSkill`)
// ============================================================================

pub(super) fn cli_and_skill_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let rd_path = resolve_rd_binary_display();
    let param_count = rune_editor_core::all_param_descriptors().len();
    let examples = format!(
        "# Discover all {param_count} GUI-synced develop parameters\n{rd_path} schema recipe\n\n# Analyze tone, Lab cast, skin tones & sharpness\n{rd_path} analyze ./shoot --ndjson\n\n# Apply preset blend + targeted nudges non-destructively\n{rd_path} edit photo.ARW --preset classic_chrome --mix 0.8 --set highlights=-0.35\n\n# Verify CIEDE2000 & highlight clipping guardrails\n{rd_path} diff photo.ARW --assert max_highlight_clip_pct=0.5\n\n# Run headless Streamable HTTP MCP from terminal\n{rd_path} mcp --http --port {}",
        s.mcp_settings.port
    );
    let copy_examples = examples.clone();
    let is_copied = s.mcp_copied_tag.as_deref() == Some("cli_ex");

    let header = section_header(
        theme,
        "CLI & Agent Skill",
        "1:1 parity between the 120 Hz Metal GUI, `rd` CLI, and local MCP server.",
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
        description: "Every slider, preset, geometry option, and layer parameter is registered in `crates/core/src/registry.rs`, keeping GUI, `rd` CLI, and MCP strictly synchronized.",
        cli_key: "rd schema recipe  ·  rd cli search <query>",
        tier: "Settings · CLI",
    };

    let skill_tip = InfoTip {
        title: "Agent Skill Discovery",
        shortcut: None,
        description: "Point Antigravity, Claude Code, OpenCode, or Codex to `skills/rune-darkroom/SKILL.md` for the full Analyze → Edit → Preview → CIEDE2000 Diff → Export loop.",
        cli_key: "skills/rune-darkroom/SKILL.md",
        tier: "Settings · Skill",
    };

    let cli_card = studio_card(theme, "settings-cli-card")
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
                            text("Headless CLI (rd)")
                                .font(ty::control_label_medium(k))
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

    let skill_card = studio_card(theme, "settings-skill-card")
        .child(settings_row(
            theme,
            "Official Agent Skill Path",
            skill_tip,
            s.hovered_info,
            text("skills/rune-darkroom/SKILL.md")
                .font(ty::mono_compact(k))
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
                    text("Resolved `rd` Binary")
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                )
                .child(
                    text(rd_path)
                        .font(ty::mono_compact(k))
                        .color(theme.ink)
                        .truncate_fade(),
                ),
        );

    col()
        .w_full()
        .gap(space::CARD_GAP)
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
        .unwrap_or_else(|| "~/.config/rune-darkroom/settings.json".to_owned());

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
        cli_key: "guard_not_source  ·  *.rune-edit.json atomic writes",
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

    let mut security_card = studio_card(theme, "settings-security-card")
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
            "RFC 6454 DNS-rebinding protection with strict u16 port parsing.",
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
            "settings-disc-invariants",
            "Security & Sandbox Invariants",
            s.settings_security_invariants_open,
            0,
            4,
            |s| s.settings_security_invariants_open = !s.settings_security_invariants_open,
        ));

    if s.settings_security_invariants_open {
        let details = [
            "• 127.0.0.1-only TCP bind with bounded request reads & concurrency limits",
            "• Strict RFC 6454 Origin + u16 port Host validation (DNS rebinding guard)",
            "• Cryptographic /dev/urandom session IDs without empty-ID DELETE bypass",
            "• RAW extension blocklist, overwrite: false default, and atomic dotfile + sync_all + rename",
        ];
        let mut box_col = col()
            .w_full()
            .gap(space::XS)
            .padding(space::XL)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.code_bg)
            .border(border::HAIRLINE, theme.divider);
        for line in details {
            box_col = box_col.child(
                text(line)
                    .font(ty::caption(k))
                    .color(theme.ink_muted)
                    .wrap(),
            );
        }
        security_card = security_card.child(box_col);
    }

    security_card = security_card.child(studio_disclosure_row(
        theme,
        "settings-disc-settings-json",
        "Live Persisted settings.json Preview",
        s.settings_security_json_open,
        0,
        0,
        |s| s.settings_security_json_open = !s.settings_security_json_open,
    ));

    if s.settings_security_json_open {
        let live_json = format_live_settings_json(s);
        security_card = security_card.child(recessed_code_block(theme, &live_json));
    }

    let storage_card = studio_card(theme, "settings-storage-card").child(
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
                            .font(ty::control_label_medium(k))
                            .color(theme.ink),
                    ),
            )
            .child(
                text(config_path)
                    .font(ty::mono_compact(k))
                    .color(theme.ink_muted)
                    .truncate_fade(),
            ),
    );

    col()
        .w_full()
        .gap(space::CARD_GAP)
        .child(header)
        .child(security_card)
        .child(storage_card)
}

fn format_live_settings_json(s: &AppState) -> String {
    let a = s.appearance;
    let auto_tools: Vec<String> = AutoTool::ALL
        .into_iter()
        .filter(|&t| s.smart.auto_settings.contains(t))
        .map(|t| format!("\"{}\"", t.slug()))
        .collect();
    let shortcuts_lines: Vec<String> = s
        .shortcuts
        .overrides
        .iter()
        .map(|(k, v)| format!("    \"{k}\": \"{v}\""))
        .collect();
    let shortcuts_block = if shortcuts_lines.is_empty() {
        "{}".to_owned()
    } else {
        format!("{{\n{}\n  }}", shortcuts_lines.join(",\n"))
    };

    format!(
        "{{\n  \"appearance\": {{\n    \"theme_mode\": \"{}\",\n    \"accent\": \"{}\",\n    \"roundness\": \"{}\",\n    \"card_surface\": \"{}\",\n    \"slider_style\": \"{}\",\n    \"canvas_mat\": \"{}\",\n    \"inspector_nav\": \"{}\",\n    \"haptics\": {}\n  }},\n  \"mcp\": {{\n    \"enabled\": {},\n    \"port\": {},\n    \"allow_live_canvas_edits\": {}\n  }},\n  \"proof_margin\": \"{}\",\n  \"auto_adjust\": [{}],\n  \"shortcuts\": {}\n}}",
        a.theme_mode.slug(),
        a.accent.slug(),
        a.roundness.slug(),
        a.card_surface.slug(),
        a.slider_style.slug(),
        a.canvas_mat.slug(),
        a.inspector_nav.slug(),
        a.haptics,
        s.mcp_settings.enabled,
        s.mcp_settings.port,
        s.mcp_settings.allow_live_canvas_edits,
        s.proof_margin.slug(),
        auto_tools.join(", "),
        shortcuts_block,
    )
}

fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 100.0 {
        format!("{mb:.0} MB")
    } else if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

fn engine_short_label(engine: SegmentationEngine) -> &'static str {
    match engine {
        SegmentationEngine::Auto => "Auto",
        SegmentationEngine::AppleVision => "Apple Vision",
        SegmentationEngine::Sam21Tiny => "SAM 2.1",
        SegmentationEngine::Sam3Tracker => "SAM 3",
        SegmentationEngine::Heuristic => "Heuristic",
    }
}
