//! Export view "Output" card: Capture One Process Recipe scaling modes, Screen / Print output
//! sharpening, embedded ICC profile toggle, plus the "Image Watermark" (logo) card. GUI-side state lives in [`ExportOutputUi`]
//! (one field on `AppState`) and is applied onto every enabled recipe at export time.

use std::path::PathBuf;

use darkrune_core::export_output::{
    ImageWatermark, OutputScale, OutputSharpenMode, PRINT_DISTANCE_RANGE_CM, PRINT_PPI_RANGE,
    WatermarkPosition,
};
use darkrune_decode::contact_sheet::{
    ContactSheetEntry, ContactSheetOptions, SheetCaption, export_contact_sheet,
};
use darkrune_decode::export_output::validate_logo_path;
use darkrune_decode::{ExportFormat, ExportOptions};
use rune::file_dialog::FileDialogOptions;
use rune::{El, TextEdit, col, el, row, text, text_input};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, border, size, space, ty, with_disabled_cursor};
use crate::ui::lighting::{MARK_CARD, MARK_CONTROL, MARK_PILL};
use crate::ui::{
    StudioButton, StudioButtonVariant, StudioSegment, StudioSegmented, StudioSlider, StudioSwitch,
    studio_hairline, studio_text_field_compact,
};

/// Scaling segments: index `0` keeps each recipe's own size.
const SCALE_SEGMENTS: [&str; 7] = [
    "Recipe", "Fixed %", "Width", "Height", "Long", "Short", "Fit",
];
/// Sharpening segments: index `0` keeps each recipe's own sharpening.
const SHARPEN_SEGMENTS: [&str; 4] = ["Recipe", "Off", "Screen", "Print"];

/// GUI state for the Export view's Process Recipe output overrides.
#[derive(Clone)]
pub struct ExportOutputUi {
    pub scale_mode: usize,
    pub scale_a: TextEdit,
    pub scale_b: TextEdit,
    pub allow_upscale: bool,
    pub sharpen_mode: usize,
    pub sharpen_amount: f32,
    pub print_distance: TextEdit,
    pub print_ppi: TextEdit,
    pub embed_icc: bool,
    pub logo_enabled: bool,
    pub logo_path: Option<PathBuf>,
    pub logo_opacity: f32,
    /// Logo long edge as % of the exported long edge (`1..=100`).
    pub logo_scale: f32,
    pub logo_position: WatermarkPosition,
    pub logo_offset_x: f32,
    pub logo_offset_y: f32,
    pub sheet_columns: u32,
    pub sheet_caption: SheetCaption,
    pub sheet_busy: bool,
}

impl Default for ExportOutputUi {
    fn default() -> Self {
        Self {
            scale_mode: 0,
            scale_a: TextEdit::new("2048"),
            scale_b: TextEdit::new("1365"),
            allow_upscale: false,
            sharpen_mode: 0,
            sharpen_amount: 0.25,
            print_distance: TextEdit::new("50"),
            print_ppi: TextEdit::new("300"),
            embed_icc: true,
            logo_enabled: false,
            logo_path: None,
            logo_opacity: 0.8,
            logo_scale: 15.0,
            logo_position: WatermarkPosition::BottomRight,
            logo_offset_x: 0.0,
            logo_offset_y: 0.0,
            sheet_columns: 4,
            sheet_caption: SheetCaption::Filename,
            sheet_busy: false,
        }
    }
}

/// Validated overrides resolved from [`ExportOutputUi`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOutputOverrides {
    pub scale: Option<(OutputScale, bool)>,
    pub sharpen: Option<(OutputSharpenMode, f32, f32, u32)>,
    pub embed_icc: bool,
    pub logo: Option<ImageWatermark>,
}

impl ExportOutputOverrides {
    /// Applies the overrides onto one recipe's options.
    pub fn apply(&self, opts: &mut ExportOptions) {
        if let Some((scale, up)) = self.scale {
            opts.scale = scale;
            opts.max_edge = None;
            opts.allow_upscale = up;
        }
        if let Some((mode, amount, cm, ppi)) = self.sharpen {
            opts.sharpen_mode = mode;
            opts.output_sharpen = amount;
            opts.print_viewing_distance_cm = cm;
            opts.print_ppi = ppi;
        }
        opts.embed_icc = self.embed_icc;
        if let Some(logo) = &self.logo {
            opts.logo_watermark = logo.clone();
        }
    }
}

fn parse_u32(edit: &TextEdit, what: &str) -> Result<u32, String> {
    edit.text
        .trim()
        .trim_end_matches("px")
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("{what} must be a whole number (got '{}')", edit.text.trim()))
}

impl ExportOutputUi {
    pub fn any_focused(&self) -> bool {
        self.scale_a.focused
            || self.scale_b.focused
            || self.print_distance.focused
            || self.print_ppi.focused
    }

    pub fn blur_all(&mut self) -> bool {
        let had = self.any_focused();
        self.scale_a.focused = false;
        self.scale_b.focused = false;
        self.print_distance.focused = false;
        self.print_ppi.focused = false;
        had
    }

    /// Parses the scaling fields (`None` keeps each recipe's own size).
    pub fn resolve_scale(&self) -> Result<Option<(OutputScale, bool)>, String> {
        let scale = match self.scale_mode {
            0 => None,
            1 => {
                let pct = self
                    .scale_a
                    .text
                    .trim()
                    .trim_end_matches('%')
                    .trim()
                    .parse::<f32>()
                    .map_err(|_| "Scale percent must be a number".to_owned())?;
                Some(OutputScale::Percent { percent: pct })
            }
            2 => Some(OutputScale::Width {
                width: parse_u32(&self.scale_a, "Width")?,
            }),
            3 => Some(OutputScale::Height {
                height: parse_u32(&self.scale_a, "Height")?,
            }),
            4 => Some(OutputScale::LongEdge {
                pixels: parse_u32(&self.scale_a, "Long edge")?,
            }),
            5 => Some(OutputScale::ShortEdge {
                pixels: parse_u32(&self.scale_a, "Short edge")?,
            }),
            _ => Some(OutputScale::Dimensions {
                width: parse_u32(&self.scale_a, "Box width")?,
                height: parse_u32(&self.scale_b, "Box height")?,
            }),
        };
        match scale {
            Some(s) => Ok(Some((s.validated()?, self.allow_upscale))),
            None => Ok(None),
        }
    }

    /// Parses and validates the text fields into [`ExportOutputOverrides`].
    pub fn resolve(&self) -> Result<ExportOutputOverrides, String> {
        let scale = self.resolve_scale()?;

        let sharpen = match self.sharpen_mode {
            0 => None,
            m => {
                let mode = OutputSharpenMode::ALL[(m - 1).min(2)];
                let (mut cm, mut ppi) = (50.0, 300);
                if mode == OutputSharpenMode::Print {
                    cm = self
                        .print_distance
                        .text
                        .trim()
                        .parse::<f32>()
                        .map_err(|_| "Viewing distance must be a number (cm)".to_owned())?;
                    let (lo, hi) = PRINT_DISTANCE_RANGE_CM;
                    if !cm.is_finite() || !(lo..=hi).contains(&cm) {
                        return Err(format!("Viewing distance must be within {lo}–{hi} cm"));
                    }
                    ppi = parse_u32(&self.print_ppi, "Print resolution")?;
                    let (lo, hi) = PRINT_PPI_RANGE;
                    if !(lo..=hi).contains(&ppi) {
                        return Err(format!("Print resolution must be within {lo}–{hi} ppi"));
                    }
                }
                Some((mode, self.sharpen_amount.clamp(0.0, 1.0), cm, ppi))
            }
        };
        let logo = if self.logo_enabled {
            let path = self
                .logo_path
                .clone()
                .ok_or_else(|| "Choose a logo file for the image watermark".to_owned())?;
            validate_logo_path(&path, None).map_err(|e| e.to_string())?;
            Some(
                ImageWatermark {
                    enabled: true,
                    path,
                    opacity: self.logo_opacity,
                    scale: self.logo_scale,
                    position: self.logo_position,
                    offset_x: self.logo_offset_x,
                    offset_y: self.logo_offset_y,
                }
                .sanitized(),
            )
        } else {
            None
        };
        Ok(ExportOutputOverrides {
            scale,
            sharpen,
            embed_icc: self.embed_icc,
            logo,
        })
    }
}

fn setting_row(k: &Kit, title: &str, caption: &str, control: El) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::MD)
        .child(
            col()
                .gap(space::MICRO)
                .min_w(0.0)
                .shrink()
                .child(
                    text(title)
                        .font(ty::control_label_medium(k))
                        .color(k.c.text_base),
                )
                .child(text(caption).font(ty::caption(k)).color(k.c.text_muted)),
        )
        .child(control)
}

fn value_input(
    k: &Kit,
    edit: &TextEdit,
    label: &str,
    placeholder: &str,
    pick: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    let theme = tokens::active_theme();
    el().w(96.0).child(
        studio_text_field_compact(theme, format!("export-input-field-{label}")).child(
            text_input(edit, ty::mono_compact(k))
                .key(format!("export-input-{label}"))
                .role("textbox")
                .label(label)
                .single_line()
                .truncate_fade()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .color(theme.ink)
                .placeholder(placeholder, theme.ink_faint)
                .caret(theme.ink, theme.accent_ring)
                .on_edit(pick),
        ),
    )
}

/// Studio slider (`0..=1`) sharing Style Lab styling, keyboard stepping, and double-click reset.
pub fn capsule_slider(
    _k: &Kit,
    key: &str,
    label: &str,
    value01: f32,
    display: String,
    set: fn(&mut AppState, f32),
) -> El {
    StudioSlider::new(key, label, value01.clamp(0.0, 1.0), 0.0..=1.0, display)
        .width(220.0)
        .coalesce_recipe_undo(false)
        .on_change(move |s, v, _, _| set(s, v.clamp(0.0, 1.0)))
        .build(tokens::active_theme())
}

fn scale_value_placeholder(mode: usize) -> (&'static str, &'static str) {
    match mode {
        1 => ("Scale", "50%"),
        2 => ("Width px", "1200"),
        3 => ("Height px", "800"),
        4 => ("Long edge px", "2048"),
        5 => ("Short edge px", "1080"),
        _ => ("Box width px", "1920"),
    }
}

fn export_card(key: &'static str) -> El {
    tokens::active_theme()
        .apply_card_surface(
            col()
                .key(key)
                .w_full()
                .padding(space::SETTINGS_CARD_PAD)
                .gap(space::MD),
        )
        .mark(MARK_CARD)
}

fn indexed_seg(
    key: &'static str,
    labels: &[&'static str],
    active: usize,
    aria: &'static str,
    on_pick: impl Fn(&mut AppState, usize) + 'static,
) -> El {
    let segs = labels
        .iter()
        .enumerate()
        .map(|(i, &l)| StudioSegment::new(i, l))
        .collect();
    StudioSegmented::new(key, active, segs)
        .compact(true)
        .equal_width(false)
        .aria_label(aria)
        .on_select(move |s: &mut AppState, i, _tx| on_pick(s, i))
        .build(tokens::active_theme())
}

/// Export view card with scaling, output sharpening, and ICC controls.
pub fn output_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let ui = &s.export_output;
    let scale_seg = indexed_seg(
        "export-scale-seg",
        &SCALE_SEGMENTS,
        ui.scale_mode,
        "Output scaling mode",
        |s, i| s.export_output.scale_mode = i.min(SCALE_SEGMENTS.len() - 1),
    );
    let sharpen_seg = indexed_seg(
        "export-sharpen-seg",
        &SHARPEN_SEGMENTS,
        ui.sharpen_mode,
        "Output sharpening mode",
        |s, i| s.export_output.sharpen_mode = i.min(SHARPEN_SEGMENTS.len() - 1),
    );

    let summary = match ui.resolve_scale() {
        Ok(scale) => match scale {
            Some((sc, up)) => {
                let [disp_w, disp_h] = s.active_display_dims();
                let [w, h] = s.recipe.geometry.cropped_output_size(disp_w, disp_h);
                let (ow, oh) = sc.target_size(w, h, up);
                format!("{} → {ow}×{oh} px", sc.label())
            }
            None => "Each recipe keeps its own size".to_owned(),
        },
        Err(e) => e,
    };

    let mut card = export_card("export-output-card")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Output Scaling & Sharpening")
                        .font(ty::dialog_title(k))
                        .color(theme.ink),
                )
                .child(
                    text(summary)
                        .font(ty::mono_compact(k))
                        .color(theme.accent)
                        .truncate_fade(),
                ),
        )
        .child(studio_hairline(theme))
        .child(
            col()
                .w_full()
                .gap(space::SM)
                .child(
                    col()
                        .gap(space::MICRO)
                        .child(
                            text("Scale")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(
                            text("Capture One scaling; never upscales unless allowed")
                                .font(ty::caption(k))
                                .color(theme.ink_muted),
                        ),
                )
                .child(scale_seg),
        );

    if ui.scale_mode > 0 {
        let (label_a, ph_a) = scale_value_placeholder(ui.scale_mode);
        let mut inputs = row().items_center().gap(space::SM).child(value_input(
            k,
            &ui.scale_a,
            label_a,
            ph_a,
            |s| &mut s.export_output.scale_a,
        ));
        if ui.scale_mode == 6 {
            inputs = inputs
                .child(text("×").font(ty::control_label(k)).color(theme.ink_muted))
                .child(value_input(k, &ui.scale_b, "Box height px", "1080", |s| {
                    &mut s.export_output.scale_b
                }));
        }
        card = card.child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .child(inputs)
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            text("Allow upscaling")
                                .font(ty::control_label(k))
                                .color(theme.ink_muted),
                        )
                        .child(
                            StudioSwitch::new(
                                "export-allow-upscale",
                                "Allow upscaling",
                                ui.allow_upscale,
                            )
                            .on_toggle(|s: &mut AppState, _tx| {
                                s.export_output.allow_upscale = !s.export_output.allow_upscale;
                            })
                            .build(theme),
                        ),
                ),
        );
    }

    card = card.child(studio_hairline(theme)).child(setting_row(
        k,
        "Output Sharpening",
        "Applied after scaling; Print follows viewing distance",
        sharpen_seg,
    ));
    if ui.sharpen_mode >= 2 {
        let amount = capsule_slider(
            k,
            "sl-export-out-sharpen",
            "Amount",
            ui.sharpen_amount,
            format!("{}%", (ui.sharpen_amount * 100.0).round() as i32),
            |s, v| s.export_output.sharpen_amount = v,
        );
        let mut r = row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(space::MD)
            .child(amount);
        if ui.sharpen_mode == 3 {
            r = r.child(
                row()
                    .items_center()
                    .gap(space::SM)
                    .child(value_input(
                        k,
                        &ui.print_distance,
                        "Viewing distance cm",
                        "50",
                        |s| &mut s.export_output.print_distance,
                    ))
                    .child(text("cm").font(ty::caption(k)).color(theme.ink_muted))
                    .child(value_input(
                        k,
                        &ui.print_ppi,
                        "Print resolution ppi",
                        "300",
                        |s| &mut s.export_output.print_ppi,
                    ))
                    .child(text("ppi").font(ty::caption(k)).color(theme.ink_muted)),
            );
        }
        card = card.child(r);
    }

    card.child(studio_hairline(theme)).child(setting_row(
        k,
        "Embed ICC Profile",
        "Tags files with their color space (kept even when stripping metadata)",
        StudioSwitch::new("export-embed-icc", "Embed ICC profile", ui.embed_icc)
            .on_toggle(|s: &mut AppState, _tx| {
                s.export_output.embed_icc = !s.export_output.embed_icc;
            })
            .build(theme),
    ))
}

fn choose_logo(tx: &mut rune::Tx) {
    let options = FileDialogOptions {
        title: "Choose Logo Watermark".into(),
        ..Default::default()
    }
    .filter("Logo image", &["png", "jpg", "jpeg", "webp"]);
    tx.open_file(options, |s: &mut AppState, result, _tx| match result {
        Ok(Some(path)) => match validate_logo_path(&path, s.image.source_path.as_deref()) {
            Ok(()) => {
                s.export_output.logo_path = Some(path);
                s.export_output.logo_enabled = true;
            }
            Err(err) => s.status_message = Some(format!("Logo watermark: {err}")),
        },
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Logo dialog error: {err}")),
    });
}

/// Export view "Image Watermark" card (PNG/JPEG/WebP logo).
pub fn logo_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let ui = &s.export_output;
    let mut card = export_card("export-logo-card").child(
        row()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                col()
                    .gap(space::MICRO)
                    .child(
                        text("Image Watermark")
                            .font(ty::dialog_title(k))
                            .color(theme.ink),
                    )
                    .child(
                        text("Composite a PNG/JPEG logo in premultiplied linear light")
                            .font(ty::caption(k))
                            .color(theme.ink_muted),
                    ),
            )
            .child(
                StudioSwitch::new(
                    "export-logo-enabled",
                    "Enable image watermark",
                    ui.logo_enabled,
                )
                .on_toggle(|s: &mut AppState, _tx| {
                    s.export_output.logo_enabled = !s.export_output.logo_enabled;
                })
                .build(theme),
            ),
    );
    if !ui.logo_enabled {
        return card;
    }
    let path_label = ui
        .logo_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "No logo selected".to_owned());
    let mut pos_row = row()
        .role("radiogroup")
        .label("Logo position")
        .w_full()
        .gap(space::XS);
    for pos in WatermarkPosition::ALL {
        let active = ui.logo_position == pos;
        pos_row = pos_row.child(
            row()
                .key(format!("logo-pos-{}", pos.cli_slug()))
                .role("radio")
                .label(format!("Logo position {}", pos.label()))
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
                    s.export_output.logo_position = pos;
                }),
        );
    }
    let logo_error = ui
        .logo_path
        .as_ref()
        .and_then(|p| validate_logo_path(p, s.image.source_path.as_deref()).err())
        .map(|e| e.to_string());
    let mut path_col = col().gap(space::MICRO).min_w(0.0).shrink().child(
        text(path_label)
            .font(ty::mono_compact(k))
            .color(theme.ink_muted)
            .truncate_fade(),
    );
    if let Some(err) = logo_error {
        path_col = path_col.child(
            text(err)
                .font(ty::caption(k))
                .color(theme.ink_faint)
                .truncate_fade(),
        );
    }
    card = card
        .child(studio_hairline(theme))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .child(path_col)
                .child(
                    StudioButton::new("Choose Logo…")
                        .variant(StudioButtonVariant::Secondary)
                        .compact(true)
                        .on_press_tx(|_: &mut AppState, tx| choose_logo(tx))
                        .build(theme),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .child(capsule_slider(
                    k,
                    "sl-export-logo-opacity",
                    "Opacity",
                    ui.logo_opacity,
                    format!("{}%", (ui.logo_opacity * 100.0).round() as i32),
                    |s, v| s.export_output.logo_opacity = v,
                ))
                .child(capsule_slider(
                    k,
                    "sl-export-logo-scale",
                    "Size",
                    (ui.logo_scale - 1.0) / 49.0,
                    format!("{:.0}%", ui.logo_scale),
                    |s, v| s.export_output.logo_scale = (1.0 + v * 49.0).round(),
                )),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .child(capsule_slider(
                    k,
                    "sl-export-logo-offset-x",
                    "Offset X",
                    (ui.logo_offset_x + 50.0) / 100.0,
                    format!("{:+.0}%", ui.logo_offset_x),
                    |s, v| s.export_output.logo_offset_x = (v * 100.0 - 50.0).round(),
                ))
                .child(capsule_slider(
                    k,
                    "sl-export-logo-offset-y",
                    "Offset Y",
                    (ui.logo_offset_y + 50.0) / 100.0,
                    format!("{:+.0}%", ui.logo_offset_y),
                    |s, v| s.export_output.logo_offset_y = (v * 100.0 - 50.0).round(),
                )),
        )
        .child(pos_row);
    card
}

const SHEET_COLUMNS: [u32; 4] = [2, 3, 4, 6];

/// Photos for a GUI contact sheet: every catalog entry, or the open photo when no catalog.
fn sheet_entries(s: &AppState) -> Vec<ContactSheetEntry> {
    let mut entries: Vec<ContactSheetEntry> = s
        .catalog
        .entries
        .iter()
        .map(|e| ContactSheetEntry {
            path: e.path.clone(),
            recipe: e.meta.recipe.clone(),
            rating: e.meta.rating,
        })
        .collect();
    if entries.is_empty()
        && let Some(p) = s.image.source_path.clone()
    {
        entries.push(ContactSheetEntry {
            path: p,
            recipe: s.recipe.clone(),
            rating: 0,
        });
    }
    entries
}

fn format_for_dest(dest: &std::path::Path) -> ExportFormat {
    match dest
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => ExportFormat::Png8,
        Some("tif" | "tiff") => ExportFormat::Tiff16,
        Some("webp") => ExportFormat::WebP,
        Some("psd") => ExportFormat::Psd16,
        _ => ExportFormat::Jpeg { quality: 90 },
    }
}

fn run_contact_sheet(s: &mut AppState, dest: PathBuf) {
    let entries = sheet_entries(s);
    if entries.is_empty() {
        s.status_message = Some("Contact sheet: open a folder or photo first".to_owned());
        return;
    }
    let output = ExportOptions {
        format: format_for_dest(&dest),
        color_space: s.export_color_space,
        embed_icc: s.export_output.embed_icc,
        ..ExportOptions::default()
    };
    let layout = ContactSheetOptions {
        columns: s.export_output.sheet_columns,
        caption: s.export_output.sheet_caption,
        title: s
            .catalog
            .entries
            .first()
            .and_then(|e| e.path.parent())
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        ..ContactSheetOptions::default()
    };
    let count = entries.len();
    let Some(handle) = s.app_handle.clone() else {
        s.status_message = Some(
            match export_contact_sheet(&entries, &dest, &layout, &output, false) {
                Ok(r) => format!("Wrote contact sheet of {} photo(s)", r.rendered),
                Err(e) => format!("Contact sheet failed: {e}"),
            },
        );
        return;
    };
    s.export_output.sheet_busy = true;
    s.status_message = Some(format!("Rendering contact sheet of {count} photo(s)…"));
    std::thread::spawn(move || {
        let result = export_contact_sheet(&entries, &dest, &layout, &output, false);
        handle.update_if(move |s, tx| {
            s.export_output.sheet_busy = false;
            let msg = match result {
                Ok(r) => format!(
                    "Wrote {}×{} contact sheet of {} photo(s) to {}{}",
                    r.width,
                    r.height,
                    r.rendered,
                    r.path.display(),
                    if r.failed.is_empty() {
                        String::new()
                    } else {
                        format!(" ({} failed)", r.failed.len())
                    }
                ),
                Err(e) => format!("Contact sheet failed: {e}"),
            };
            s.status_message = Some(msg.clone());
            tx.announce(msg, rune::LiveRegion::Polite);
            true
        });
    });
}

fn choose_contact_sheet_dest(tx: &mut rune::Tx) {
    let options = FileDialogOptions {
        title: "Save Contact Sheet".into(),
        file_name: Some("Contact_Sheet.jpg".into()),
        ..Default::default()
    }
    .filter(
        "Contact sheet",
        &["jpg", "jpeg", "png", "tif", "tiff", "webp", "psd"],
    );
    tx.save_file(options, |s: &mut AppState, result, _tx| match result {
        Ok(Some(dest)) => run_contact_sheet(s, dest),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Contact sheet dialog error: {err}")),
    });
}

/// Export view "Contact Sheet" card.
pub fn contact_sheet_card(s: &AppState, k: &Kit) -> El {
    let ui = &s.export_output;
    let count = sheet_entries(s).len();
    let col_idx = SHEET_COLUMNS
        .iter()
        .position(|c| *c == ui.sheet_columns)
        .unwrap_or(1);
    let cols_seg = indexed_seg(
        "export-sheet-cols-seg",
        &["2", "3", "4", "6"],
        col_idx,
        "Contact sheet columns",
        |s, i| s.export_output.sheet_columns = SHEET_COLUMNS[i.min(SHEET_COLUMNS.len() - 1)],
    );
    let cap_idx = match ui.sheet_caption {
        SheetCaption::None => 0,
        SheetCaption::Filename => 1,
        SheetCaption::FilenameRating => 2,
    };
    let caption_seg = indexed_seg(
        "export-sheet-cap-seg",
        &["None", "Filename", "+ Rating"],
        cap_idx,
        "Contact sheet captions",
        |s, i| {
            s.export_output.sheet_caption = match i {
                0 => SheetCaption::None,
                1 => SheetCaption::Filename,
                _ => SheetCaption::FilenameRating,
            };
        },
    );
    export_card("export-contact-sheet-card")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::MD)
                .child(
                    col()
                        .gap(space::MICRO)
                        .min_w(0.0)
                        .shrink()
                        .child(
                            text("Contact Sheet")
                                .font(ty::dialog_title(k))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(format!(
                                "Labelled grid of {count} photo(s) in the output color space"
                            ))
                            .font(ty::caption(k))
                            .color(k.c.text_muted),
                        ),
                )
                .child({
                    let theme = tokens::active_theme();
                    let disabled = ui.sheet_busy || count == 0;
                    let btn = StudioButton::new(if ui.sheet_busy {
                        "Rendering…"
                    } else {
                        "Export Contact Sheet…"
                    })
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .disabled(disabled)
                    .on_press_tx(|_: &mut AppState, tx| choose_contact_sheet_dest(tx))
                    .build(theme);
                    with_disabled_cursor(btn, disabled)
                }),
        )
        .child(studio_hairline(tokens::active_theme()))
        .child(setting_row(k, "Columns", "Grid columns", cols_seg))
        .child(setting_row(
            k,
            "Captions",
            "Printed under every cell",
            caption_seg,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ui_keeps_recipe_settings() {
        let o = ExportOutputUi::default().resolve().unwrap();
        assert_eq!(o.scale, None);
        assert_eq!(o.sharpen, None);
        let mut opts = ExportOptions {
            max_edge: Some(2048),
            ..ExportOptions::default()
        };
        o.apply(&mut opts);
        assert_eq!(opts.max_edge, Some(2048));
        assert!(opts.embed_icc);
    }

    #[test]
    fn resolve_parses_fit_box_and_print_sharpening() {
        let ui = ExportOutputUi {
            scale_mode: 6,
            scale_a: TextEdit::new("1920"),
            scale_b: TextEdit::new("1080"),
            sharpen_mode: 3,
            print_distance: TextEdit::new("80"),
            print_ppi: TextEdit::new("240"),
            ..ExportOutputUi::default()
        };
        let o = ui.resolve().unwrap();
        assert_eq!(
            o.scale,
            Some((
                OutputScale::Dimensions {
                    width: 1920,
                    height: 1080
                },
                false
            ))
        );
        assert_eq!(o.sharpen, Some((OutputSharpenMode::Print, 0.25, 80.0, 240)));
        let mut opts = ExportOptions {
            max_edge: Some(2048),
            ..ExportOptions::default()
        };
        o.apply(&mut opts);
        assert_eq!(opts.max_edge, None);
        assert_eq!(opts.print_ppi, 240);

        let bad = ExportOutputUi {
            scale_mode: 2,
            scale_a: TextEdit::new("abc"),
            ..ExportOutputUi::default()
        };
        assert!(bad.resolve().is_err());
        let bad_ppi = ExportOutputUi {
            sharpen_mode: 3,
            print_ppi: TextEdit::new("5"),
            ..ExportOutputUi::default()
        };
        assert!(bad_ppi.resolve().is_err());
        let no_logo = ExportOutputUi {
            logo_enabled: true,
            ..ExportOutputUi::default()
        };
        assert!(no_logo.resolve().is_err());
    }
}
