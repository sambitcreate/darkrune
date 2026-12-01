//! Dedicated Capture One-style Multi-Recipe Export view (`⌘⇧E`) with simultaneous
//! Process Recipes, Dynamic Naming Tokens + live filename preview, Text Watermarks,
//! Display P3 / sRGB color space selection, and EXIF metadata stripping.

use darkrune_decode::{ExportColorSpace, ExportFormat, WatermarkPosition};
use rune::file_dialog::FileDialogOptions;
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Kit, ScrollBar as _, ScrollBarStyle};
use rune_theme_opencode::icons;

use crate::menu::trigger_export_dialog;
use crate::state::AppState;
use crate::tokens::{self, border, size, space, ty, with_disabled_cursor};
use crate::ui::lighting::{MARK_CARD, MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSlider, StudioSwitch, studio_hairline, studio_text_field,
};

const NAMING_TOKENS: [&str; 6] = [
    "{ImageName}",
    "{Recipe}",
    "{Variant}",
    "{Date}",
    "{ISO}",
    "{Counter}",
];

/// Full-workspace Multi-Recipe Export view shown when `s.show_export` is `true`.
pub fn export_view(s: &AppState, k: &Kit) -> El {
    let enabled_count = s.export_recipes.iter().filter(|r| r.enabled).count();
    let [disp_w, disp_h] = s.active_display_dims();
    let [out_w, out_h] = s.recipe.geometry.cropped_output_size(disp_w, disp_h);

    let sidebar = export_sidebar(s, k, enabled_count, out_w, out_h);

    let content = col()
        .w_full()
        .max_w(size::EXPORT_CONTENT_MAX_W)
        .gap(space::XL)
        .child(recipes_card(s, k))
        .child(naming_card(s, k))
        .child(crate::export_output_view::output_card(s, k))
        .child(watermark_card(s, k))
        .child(crate::export_output_view::logo_card(s, k))
        .child(color_and_metadata_card(s, k))
        .child(crate::export_output_view::contact_sheet_card(s, k))
        .child(export_action_bar(s, k, enabled_count));

    let scroll_viewport = col()
        .key("export-scroll")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(size::SCROLL_FADE)
        .scroll_margin(size::SCROLL_FADE)
        .on_layout_tx(|_: &mut AppState, _, tx| tx.live_only())
        .child(
            col()
                .w_full()
                .px(space::MODAL_PAD)
                .py(space::MODAL_PAD)
                .items_center()
                .child(content),
        );

    row()
        .key("export-view")
        .role("region")
        .label("Multi-Recipe Export")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(k.c.page)
        .child(sidebar)
        .child(scroll_viewport.scroll_bar_styled(ScrollBarStyle::scroll_view(k)))
}

fn export_sidebar(s: &AppState, k: &Kit, enabled_count: usize, out_w: u32, out_h: u32) -> El {
    let theme = tokens::active_theme();
    let back_btn = StudioButton::new("← Back to Darkroom")
        .variant(StudioButtonVariant::Secondary)
        .full_width(true)
        .on_press_tx(|s: &mut AppState, tx| s.set_show_export_tx(false, tx))
        .build(theme);

    let quick_single = StudioButton::new("Quick Single File…")
        .variant(StudioButtonVariant::Ghost)
        .compact(true)
        .icon(&icons::SHARE)
        .on_press_tx(|s: &mut AppState, tx| trigger_export_dialog(s, tx))
        .build(theme);

    col()
        .key("export-sidebar")
        .w(size::EXPORT_SIDEBAR_W)
        .h_full()
        .px(space::XL)
        .py(space::XL)
        .gap(space::LG)
        .fill(theme.chrome_bg)
        .border_sides(
            [border::NONE, border::REGULAR, border::NONE, border::NONE],
            theme.divider,
        )
        .child(back_btn)
        .child(
            text("Process Recipes")
                .font(ty::group_label(k))
                .color(theme.ink_faint),
        )
        .child(
            theme
                .apply_card_surface(col().gap(space::SM).padding(space::LG))
                .mark(MARK_CARD)
                .child(
                    text(s.active_display_name())
                        .font(ty::control_label_medium(k))
                        .color(theme.ink)
                        .truncate_fade(),
                )
                .child(
                    text(format!("Source Crop: {out_w}×{out_h} px"))
                        .font(ty::mono_compact(k))
                        .color(theme.ink_muted),
                )
                .child(
                    text(format!(
                        "Variant: V{} · {}",
                        s.active_variant_index() + 1,
                        s.export_color_space.label()
                    ))
                    .font(ty::mono_compact(k))
                    .color(theme.ink_muted)
                    .truncate_fade(),
                )
                .child(
                    StudioBadge::new(format!("{enabled_count} Active Recipe(s)"))
                        .tone(if enabled_count > 0 {
                            StudioBadgeTone::Accent
                        } else {
                            StudioBadgeTone::Neutral
                        })
                        .build(theme),
                ),
        )
        .child(quick_single)
        .child(el().grow(1.0))
        .child(
            col()
                .gap(space::XXS)
                .child(
                    text("Originals Protected")
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                )
                .child(
                    text("Atomic writes · source files never overwritten")
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                ),
        )
}

fn export_card(_k: &Kit) -> El {
    let theme = tokens::active_theme();
    theme
        .apply_card_surface(
            col()
                .w_full()
                .padding(space::SETTINGS_CARD_PAD)
                .gap(space::MD),
        )
        .mark(MARK_CARD)
}

fn format_summary(fmt: ExportFormat, max_edge: Option<u32>, sharpen: f32) -> String {
    let fmt_str = match fmt {
        ExportFormat::Jpeg { quality } => format!("JPEG {quality}%"),
        ExportFormat::Png8 => "PNG 8-bit".to_owned(),
        ExportFormat::Png16 => "PNG 16-bit".to_owned(),
        ExportFormat::Tiff16 => "TIFF 16-bit".to_owned(),
        ExportFormat::WebP => "WebP".to_owned(),
        ExportFormat::Psd8 => "PSD 8-bit".to_owned(),
        ExportFormat::Psd16 => "PSD 16-bit".to_owned(),
    };
    let size_str = match max_edge {
        Some(edge) => format!("{edge}px long edge"),
        None => "Full Resolution".to_owned(),
    };
    if sharpen > 0.01 {
        format!("{fmt_str} · {size_str} · Screen Sharpen")
    } else {
        format!("{fmt_str} · {size_str}")
    }
}

/// Short label for the per-recipe output format picker chip.
fn format_chip_label(fmt: ExportFormat) -> &'static str {
    match fmt {
        ExportFormat::Jpeg { .. } => "JPEG",
        ExportFormat::Png8 => "PNG 8",
        ExportFormat::Png16 => "PNG 16",
        ExportFormat::Tiff16 => "TIFF 16",
        ExportFormat::WebP => "WebP",
        ExportFormat::Psd8 => "PSD 8",
        ExportFormat::Psd16 => "PSD 16",
    }
}

/// Cycles a recipe's output format (JPEG → PNG 8 → PNG 16 → TIFF 16 → WebP → PSD 8 → PSD 16).
fn next_export_format(fmt: ExportFormat) -> ExportFormat {
    match fmt {
        ExportFormat::Jpeg { .. } => ExportFormat::Png8,
        ExportFormat::Png8 => ExportFormat::Png16,
        ExportFormat::Png16 => ExportFormat::Tiff16,
        ExportFormat::Tiff16 => ExportFormat::WebP,
        ExportFormat::WebP => ExportFormat::Psd8,
        ExportFormat::Psd8 => ExportFormat::Psd16,
        ExportFormat::Psd16 => ExportFormat::Jpeg { quality: 92 },
    }
}

fn recipes_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let mut rows = col().w_full().gap(space::SM);
    for (idx, spec) in s.export_recipes.iter().enumerate() {
        let preview = s.preview_export_filename(spec);
        let summary = format_summary(
            spec.options.format,
            spec.options.max_edge,
            spec.options.output_sharpen,
        );
        let enabled = spec.enabled;
        let item = row()
            .key(format!("export-recipe-row-{idx}"))
            .w_full()
            .items_center()
            .justify_between()
            .gap(space::MD)
            .px(space::LG)
            .py(space::MD)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(if enabled {
                theme.elevated_bg
            } else {
                theme.recessed_bg
            })
            .border(
                border::HAIRLINE,
                if enabled {
                    theme.border_strong
                } else {
                    theme.divider
                },
            )
            .mark(MARK_FLAT)
            .child(
                row()
                    .items_center()
                    .gap(space::MD)
                    .child(
                        StudioSwitch::new(
                            format!("export-recipe-toggle-{idx}"),
                            format!("Enable {}", spec.name),
                            enabled,
                        )
                        .compact(true)
                        .on_toggle(move |s: &mut AppState, tx| {
                            if let Some(r) = s.export_recipes.get_mut(idx) {
                                r.enabled = !r.enabled;
                                s.sync_window_state(tx);
                            }
                        })
                        .build(theme),
                    )
                    .child(
                        col()
                            .gap(space::MICRO)
                            .child(
                                text(spec.name.as_str())
                                    .font(ty::control_label_medium(k))
                                    .color(if enabled { theme.ink } else { theme.ink_muted }),
                            )
                            .child(text(summary).font(ty::caption(k)).color(theme.ink_faint)),
                    ),
            )
            .child(
                row()
                    .items_center()
                    .gap(space::MD)
                    .min_w(0.0)
                    .shrink()
                    .child(
                        text(preview)
                            .font(ty::mono_compact(k))
                            .color(if enabled {
                                theme.accent
                            } else {
                                theme.ink_faint
                            })
                            .shrink()
                            .truncate_fade(),
                    )
                    .child(
                        StudioButton::new(format_chip_label(spec.options.format))
                            .key(format!("export-recipe-format-{idx}"))
                            .variant(StudioButtonVariant::Secondary)
                            .compact(true)
                            .on_press_tx(move |s: &mut AppState, tx| {
                                if let Some(r) = s.export_recipes.get_mut(idx) {
                                    r.options.format = next_export_format(r.options.format);
                                    s.sync_window_state(tx);
                                }
                            })
                            .build(theme),
                    ),
            );
        rows = rows.child(item);
    }

    export_card(k)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Simultaneous Export Recipes")
                        .font(ty::dialog_title(k))
                        .color(theme.ink),
                )
                .child(
                    text("Checked recipes export in one atomic pass")
                        .font(ty::caption(k))
                        .color(theme.ink_muted),
                ),
        )
        .child(studio_hairline(theme))
        .child(rows)
}

fn naming_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let preview_name = s
        .export_recipes
        .iter()
        .find(|r| r.enabled)
        .or_else(|| s.export_recipes.first())
        .map(|spec| s.preview_export_filename(spec))
        .unwrap_or_else(|| "Editorial_Portrait.jpg".to_owned());

    let mut chips = row().w_full().gap(space::XS).flex_wrap();
    for token in NAMING_TOKENS {
        chips = chips.child(
            row()
                .key(format!("token-chip-{token}"))
                .role("button")
                .label(format!("Insert naming token {token}"))
                .focusable(true)
                .press_scale(0.97)
                .px(space::MD)
                .h(size::PILL_COMPACT_H)
                .center()
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.recessed_bg)
                .hover(theme.recessed_hover)
                .border(border::HAIRLINE, theme.border)
                .mark(MARK_CONTROL)
                .child(text(token).font(ty::code_inline(k)).color(theme.ink_muted))
                .on_press(move |s: &mut AppState| {
                    if !s.export_naming_edit.text.is_empty()
                        && !s.export_naming_edit.text.ends_with('_')
                    {
                        s.export_naming_edit.insert("_");
                    }
                    s.export_naming_edit.insert(token);
                }),
        );
    }

    export_card(k)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .child(
                    text("Output Naming Template")
                        .font(ty::dialog_title(k))
                        .color(theme.ink),
                )
                .child(
                    text(format!("Preview: {preview_name}"))
                        .font(ty::mono_compact(k))
                        .color(theme.accent)
                        .shrink()
                        .truncate_fade(),
                ),
        )
        .child(
            studio_text_field(theme, "export-naming-field").child(
                text_input(&s.export_naming_edit, ty::control_label(k))
                    .key("export-naming-input")
                    .role("textbox")
                    .label("Output naming template")
                    .single_line()
                    .truncate_fade()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .color(theme.ink)
                    .placeholder("{ImageName}_{Recipe}", theme.ink_faint)
                    .caret(theme.ink, theme.accent_ring)
                    .on_edit(|s: &mut AppState| &mut s.export_naming_edit),
            ),
        )
        .child(chips)
}

fn watermark_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let opacity_pct = (s.export_watermark_opacity * 100.0).round() as i32;
    let opacity_capsule = StudioSlider::new(
        "sl-export-wm-opacity",
        "Opacity",
        s.export_watermark_opacity,
        0.0..=1.0,
        format!("{opacity_pct}%"),
    )
    .reset_val(0.35)
    .width(240.0)
    .coalesce_recipe_undo(false)
    .on_change(|s, v, _, _| {
        s.export_watermark_opacity = v.clamp(0.0, 1.0);
    })
    .build(theme);

    let mut pos_row = row()
        .role("radiogroup")
        .label("Watermark position")
        .w_full()
        .gap(space::XS);
    for pos in WatermarkPosition::ALL {
        let active = s.export_watermark_position == pos;
        pos_row = pos_row.child(
            row()
                .key(format!("wm-pos-{}", pos.cli_slug()))
                .role("radio")
                .label(format!("Watermark position {}", pos.label()))
                .checked(active)
                .focusable(true)
                .press_scale(0.97)
                .grow(1.0)
                .min_w(0.0)
                .h(size::PILL_H)
                .center()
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
                        theme.accent.alpha(0.45)
                    } else {
                        theme.border
                    },
                )
                .mark(if active { MARK_PILL } else { MARK_CONTROL })
                .child(
                    text(pos.label())
                        .font(if active {
                            ty::button_compact(k)
                        } else {
                            ty::button_compact_rest(k)
                        })
                        .color(if active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        }),
                )
                .on_press(move |s: &mut AppState| {
                    s.export_watermark_position = pos;
                }),
        );
    }

    let mut card = export_card(k).child(
        row()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                col()
                    .gap(space::MICRO)
                    .child(
                        text("Text Watermark")
                            .font(ty::dialog_title(k))
                            .color(theme.ink),
                    )
                    .child(
                        text("Composite anti-aliased branding onto exported files")
                            .font(ty::caption(k))
                            .color(theme.ink_muted),
                    ),
            )
            .child(
                StudioSwitch::new(
                    "export-text-watermark",
                    "Enable text watermark",
                    s.export_watermark_enabled,
                )
                .on_toggle(|s: &mut AppState, _tx| {
                    s.export_watermark_enabled = !s.export_watermark_enabled;
                })
                .build(theme),
            ),
    );

    if s.export_watermark_enabled {
        card = card
            .child(studio_hairline(theme))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(space::MD)
                    .child(
                        el().grow(1.0).min_w(0.0).child(
                            studio_text_field(theme, "export-watermark-field").child(
                                text_input(&s.export_watermark_edit, ty::control_label(k))
                                    .key("export-watermark-input")
                                    .role("textbox")
                                    .label("Watermark text")
                                    .single_line()
                                    .truncate_fade()
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0)
                                    .color(theme.ink)
                                    .placeholder("© Photographer Name", theme.ink_faint)
                                    .caret(theme.ink, theme.accent_ring)
                                    .on_edit(|s: &mut AppState| &mut s.export_watermark_edit),
                            ),
                        ),
                    )
                    .child(opacity_capsule),
            )
            .child(pos_row);
    }
    card
}

fn color_and_metadata_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let cs_seg = StudioSegmented::new(
        "export-color-space-seg",
        s.export_color_space,
        vec![
            StudioSegment::new(ExportColorSpace::Srgb, "sRGB"),
            StudioSegment::new(ExportColorSpace::DisplayP3, "Display P3"),
            StudioSegment::new(ExportColorSpace::AdobeRgb, "Adobe RGB"),
        ],
    )
    .compact(true)
    .equal_width(false)
    .aria_label("Export color space")
    .on_select(|s: &mut AppState, cs, _tx| {
        s.export_color_space = cs;
    })
    .build(theme);

    export_card(k)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    col()
                        .gap(space::MICRO)
                        .child(
                            text("Output Color Space")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(
                            text(if s.export_output.embed_icc {
                                "Convert to sRGB, Display P3, or Adobe RGB (1998) with embedded ICC profile"
                            } else {
                                "Convert to sRGB, Display P3, or Adobe RGB (1998) (ICC embedding off)"
                            })
                            .font(ty::caption(k))
                            .color(theme.ink_muted),
                        ),
                )
                .child(cs_seg),
        )
        .child(studio_hairline(theme))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    col()
                        .gap(space::MICRO)
                        .child(
                            text("Strip EXIF & Camera Metadata")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(
                            text("Remove camera, lens, and GPS metadata from exported deliverables")
                                .font(ty::caption(k))
                                .color(theme.ink_muted),
                        ),
                )
                .child(
                    StudioSwitch::new(
                        "export-strip-metadata",
                        "Strip EXIF metadata",
                        s.export_strip_metadata,
                    )
                    .on_toggle(|s: &mut AppState, _tx| {
                        s.export_strip_metadata = !s.export_strip_metadata;
                    })
                    .build(theme),
                ),
        )
}

fn trigger_multi_recipe_folder_export(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose Export Output Folder".into(),
        ..Default::default()
    };
    tx.open_folder(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(dir)) => s.run_multi_recipe_export_tx(dir, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Export folder dialog error: {err}")),
    });
}

fn export_action_bar(s: &AppState, k: &Kit, enabled_count: usize) -> El {
    let theme = tokens::active_theme();
    let dest_label = s
        .export_output_dir
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "Select output folder on export…".to_owned());

    theme
        .apply_card_surface(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .px(space::XXL)
                .py(space::LG),
        )
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .min_w(0.0)
                .shrink()
                .child(
                    icon(&icons::FOLDER, size::ICON_MD)
                        .color(theme.ink_muted)
                        .a11y_hidden(),
                )
                .child(
                    text(dest_label)
                        .font(ty::mono_compact(k))
                        .color(theme.ink_muted)
                        .truncate_fade(),
                ),
        )
        .child({
            let export_disabled = enabled_count == 0;
            let btn = StudioButton::new(format!("Export {enabled_count} Recipe(s)…"))
                .variant(StudioButtonVariant::PrimaryCta)
                .icon(&icons::SHARE)
                .disabled(export_disabled)
                .on_press_tx(|_: &mut AppState, tx| trigger_multi_recipe_folder_export(tx))
                .build(theme);
            with_disabled_cursor(btn, export_disabled)
        })
}
