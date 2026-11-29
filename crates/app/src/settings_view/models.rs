//! Settings Section 4 (`AI Models`).

use rune::file_dialog::FileDialogOptions;
use rune::{El, col, el, row, text};
use rune_editor_core::{
    ModelId, ModelInstallState, ModelStatus, SegmentationEngine, models_root_dir,
};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, ModelDownloadPhase};
use crate::tokens::{border, radius, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSwitch, StudioTheme, studio_card, studio_card_padded, studio_hairline,
};
use crate::widgets::info_badge;

use super::{section_header, with_disabled_cursor};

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
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            StudioSwitch::new(
                                format!("ai-license-{}", id.id()),
                                format!("Accept {}", spec.license),
                                license_ok,
                            )
                            .on_toggle(move |s: &mut AppState, _tx| {
                                s.toggle_ai_license_acceptance(id);
                            })
                            .build(theme),
                        )
                        .child(
                            text(format!(
                                "Accept {} to enable download or local import",
                                spec.license
                            ))
                            .font(ty::caption(k))
                            .color(theme.ink),
                        ),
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
