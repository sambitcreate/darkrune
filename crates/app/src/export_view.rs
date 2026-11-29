//! Dedicated Capture One-style Multi-Recipe Export view (`⌘⇧E`) with simultaneous
//! Process Recipes, Dynamic Naming Tokens + live filename preview, Text Watermarks,
//! Display P3 / sRGB color space selection, and EXIF metadata stripping.

use rune::file_dialog::FileDialogOptions;
use rune::{Cursor, Drag, El, Phase, ScrollSpec, Tx, col, el, icon, row, text};
use rune_editor_decode::{ExportColorSpace, ExportFormat, WatermarkPosition};
use rune_kit::{
    Button, ButtonVariant, Checkbox, ControlSize, Divider, Kit, ScrollBar as _, ScrollBarStyle,
    Switch, TextInput,
};
use rune_theme_opencode::icons;

use crate::menu::trigger_export_dialog;
use crate::state::AppState;
use crate::tokens::{self, border, color, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSwitch, studio_hairline,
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
    let [out_w, out_h] = s
        .recipe
        .geometry
        .cropped_output_size(s.image.width, s.image.height);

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
        .w(size::SETTINGS_SIDEBAR_W)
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
            text("PROCESS RECIPES")
                .font(ty::section_header(k))
                .color(theme.ink_faint),
        )
        .child(
            theme
                .apply_card_surface(col().gap(space::SM).padding(space::LG))
                .child(
                    text(s.image.display_name.as_str())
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
                    text("Inviolable Originals")
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint),
                )
                .child(
                    text("Atomic write + guard_not_source")
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint),
                ),
        )
}

fn export_card(_k: &Kit) -> El {
    let theme = tokens::active_theme();
    theme.apply_card_surface(col().w_full().px(space::XXL).py(space::XL).gap(space::MD))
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
            .radius(k.radius.md)
            .fill(if enabled { k.c.layer_01 } else { k.c.bg_deep })
            .border(
                border::HAIRLINE,
                if enabled {
                    k.c.border_strong
                } else {
                    k.c.border_muted
                },
            )
            .child(
                row()
                    .items_center()
                    .gap(space::MD)
                    .child(
                        Checkbox::new(enabled)
                            .label(format!("Enable {}", spec.name))
                            .hide_label()
                            .on_toggle_tx(move |s: &mut AppState, tx| {
                                if let Some(r) = s.export_recipes.get_mut(idx) {
                                    r.enabled = !r.enabled;
                                    s.sync_window_state(tx);
                                }
                            })
                            .build(k),
                    )
                    .child(
                        col()
                            .gap(space::MICRO)
                            .child(
                                text(spec.name.as_str())
                                    .font(ty::control_label_medium(k))
                                    .color(if enabled {
                                        k.c.text_base
                                    } else {
                                        k.c.text_muted
                                    }),
                            )
                            .child(text(summary).font(ty::caption(k)).color(k.c.text_faint)),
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
                                k.c.text_accent
                            } else {
                                k.c.text_faint
                            })
                            .shrink()
                            .truncate_fade(),
                    )
                    .child(
                        Button::new(format_chip_label(spec.options.format))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press_tx(move |s: &mut AppState, tx| {
                                if let Some(r) = s.export_recipes.get_mut(idx) {
                                    r.options.format = next_export_format(r.options.format);
                                    s.sync_window_state(tx);
                                }
                            })
                            .build(k)
                            .key(format!("export-recipe-format-{idx}")),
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
                        .color(k.c.text_base),
                )
                .child(
                    text("Checked recipes export in one atomic pass")
                        .font(ty::caption(k))
                        .color(k.c.text_muted),
                ),
        )
        .child(Divider::horizontal().build(k))
        .child(rows)
}

fn naming_card(s: &AppState, k: &Kit) -> El {
    let preview_name = s
        .export_recipes
        .iter()
        .find(|r| r.enabled)
        .or_else(|| s.export_recipes.first())
        .map(|spec| s.preview_export_filename(spec))
        .unwrap_or_else(|| "Editorial_Portrait.jpg".to_owned());

    let mut chips = row().w_full().gap(space::XS);
    for token in NAMING_TOKENS {
        chips = chips.child(
            row()
                .key(format!("token-chip-{token}"))
                .role("button")
                .label(format!("Insert naming token {token}"))
                .focusable(true)
                .px(space::MD)
                .h(size::PILL_COMPACT_H)
                .center()
                .radius(k.radius.sm)
                .fill(k.c.layer_01)
                .hover(k.c.hover)
                .border(border::HAIRLINE, k.c.border_base)
                .child(text(token).font(ty::mono_micro(k)).color(k.c.text_muted))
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
                        .color(k.c.text_base),
                )
                .child(
                    text(format!("Preview: {preview_name}"))
                        .font(ty::mono_compact(k))
                        .color(k.c.text_accent)
                        .shrink()
                        .truncate_fade(),
                ),
        )
        .child(
            TextInput::new(&s.export_naming_edit)
                .placeholder("{ImageName}_{Recipe}")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.export_naming_edit)
                .build(k),
        )
        .child(chips)
}

fn watermark_card(s: &AppState, k: &Kit) -> El {
    let opacity_pct = (s.export_watermark_opacity * 100.0).round() as i32;
    let bar_w = 240.0_f32;
    let fill_w = (s.export_watermark_opacity.clamp(0.0, 1.0) * bar_w).max(0.0);

    let opacity_capsule = el()
        .key("sl-export-wm-opacity")
        .role("slider")
        .label("Watermark opacity")
        .cursor(Cursor::ResizeColumn)
        .w(bar_w)
        .h(size::CAPSULE_SLIDER_H)
        .radius(k.radius.lg)
        .fill(color::capsule_bg(k))
        .hover(color::capsule_hover(k))
        .border(border::HAIRLINE, k.c.border_base)
        .clip_rounded(k.radius.lg)
        .child(
            el().absolute(0.0, 0.0)
                .size(fill_w, size::CAPSULE_SLIDER_H)
                .fill(color::capsule_fill(k))
                .a11y_hidden(),
        )
        .child(
            row()
                .w_full()
                .h_full()
                .px(space::LG)
                .items_center()
                .justify_between()
                .child(
                    text("Opacity")
                        .font(ty::control_label(k))
                        .color(k.c.text_muted),
                )
                .child(
                    text(format!("{opacity_pct}%"))
                        .font(ty::mono_value(k))
                        .color(k.c.text_base),
                ),
        )
        .on_drag(|s: &mut AppState, d: &mut Drag, _| {
            if matches!(d.phase, Phase::Down | Phase::Move | Phase::Up) {
                s.export_watermark_opacity = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            }
        });

    let mut pos_row = row().w_full().gap(space::XS);
    for pos in WatermarkPosition::ALL {
        let active = s.export_watermark_position == pos;
        pos_row = pos_row.child(
            row()
                .key(format!("wm-pos-{}", pos.cli_slug()))
                .role("radio")
                .label(format!("Watermark position {}", pos.label()))
                .checked(active)
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .h(size::PILL_H)
                .center()
                .radius(k.radius.sm)
                .fill(color::pill_fill(k, active))
                .hover(k.c.hover)
                .border(
                    if active {
                        border::REGULAR
                    } else {
                        border::HAIRLINE
                    },
                    color::pill_border(k, active),
                )
                .child(
                    text(pos.label())
                        .font(ty::section_header(k))
                        .color(if active {
                            k.c.text_accent
                        } else {
                            k.c.text_muted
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
                            .color(k.c.text_base),
                    )
                    .child(
                        text("Composite anti-aliased branding onto exported files")
                            .font(ty::caption(k))
                            .color(k.c.text_muted),
                    ),
            )
            .child(
                Switch::new(s.export_watermark_enabled)
                    .label("Enable text watermark")
                    .hide_label()
                    .on_toggle(|s: &mut AppState| {
                        s.export_watermark_enabled = !s.export_watermark_enabled;
                    })
                    .build(k),
            ),
    );

    if s.export_watermark_enabled {
        card = card
            .child(Divider::horizontal().build(k))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(space::MD)
                    .child(
                        el().grow(1.0).min_w(0.0).child(
                            TextInput::new(&s.export_watermark_edit)
                                .placeholder("© Photographer Name")
                                .width(None)
                                .on_edit(|s: &mut AppState| &mut s.export_watermark_edit)
                                .build(k),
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
                            text("Convert to sRGB, Display P3, or Adobe RGB (1998) with an embedded ICC profile")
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
            if export_disabled {
                btn.cursor(Cursor::NotAllowed)
            } else {
                btn
            }
        })
}
