//! Export view "Output" card: Capture One Process Recipe scaling modes, Screen / Print output
//! sharpening, and embedded ICC profile toggle. GUI-side state lives in [`ExportOutputUi`]
//! (one field on `AppState`) and is applied onto every enabled recipe at export time.

use rune::{Cursor, Drag, El, Phase, TextEdit, col, el, row, text};
use rune_editor_core::export_output::{
    OutputScale, OutputSharpenMode, PRINT_DISTANCE_RANGE_CM, PRINT_PPI_RANGE,
};
use rune_editor_decode::ExportOptions;
use rune_kit::{Divider, Kit, SegmentedControl, Switch, TextInput};

use crate::state::AppState;
use crate::tokens::{border, color, size, space, ty};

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
        }
    }
}

/// Validated overrides resolved from [`ExportOutputUi`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOutputOverrides {
    pub scale: Option<(OutputScale, bool)>,
    pub sharpen: Option<(OutputSharpenMode, f32, f32, u32)>,
    pub embed_icc: bool,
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

    /// Parses and validates the text fields into [`ExportOutputOverrides`].
    pub fn resolve(&self) -> Result<ExportOutputOverrides, String> {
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
        let scale = match scale {
            Some(s) => Some((s.validated()?, self.allow_upscale)),
            None => None,
        };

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
        Ok(ExportOutputOverrides {
            scale,
            sharpen,
            embed_icc: self.embed_icc,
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
    el().w(96.0).child(
        TextInput::new(edit)
            .label(label)
            .placeholder(placeholder)
            .width(None)
            .on_edit(pick)
            .build(k),
    )
}

/// Capsule drag slider (`0..=1`) matching the watermark opacity control.
pub fn capsule_slider(
    k: &Kit,
    key: &str,
    label: &str,
    value01: f32,
    display: String,
    set: fn(&mut AppState, f32),
) -> El {
    let bar_w = 220.0_f32;
    let fill_w = (value01.clamp(0.0, 1.0) * bar_w).max(0.0);
    el().key(key)
        .role("slider")
        .label(label)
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
                .child(text(label).font(ty::control_label(k)).color(k.c.text_muted))
                .child(text(display).font(ty::mono_value(k)).color(k.c.text_base)),
        )
        .on_drag(move |s: &mut AppState, d: &mut Drag, _| {
            if matches!(d.phase, Phase::Down | Phase::Move | Phase::Up) {
                set(s, (d.x / d.w.max(1.0)).clamp(0.0, 1.0));
            }
        })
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

/// Export view card with scaling, output sharpening, and ICC controls.
pub fn output_card(s: &AppState, k: &Kit) -> El {
    let ui = &s.export_output;
    let scale_seg = SegmentedControl::new(&SCALE_SEGMENTS, Some(ui.scale_mode))
        .label("Output scaling mode")
        .fit()
        .on_pick(|s: &mut AppState, i, _| {
            s.export_output.scale_mode = i.min(SCALE_SEGMENTS.len() - 1);
        })
        .build(k);
    let sharpen_seg = SegmentedControl::new(&SHARPEN_SEGMENTS, Some(ui.sharpen_mode))
        .label("Output sharpening mode")
        .fit()
        .on_pick(|s: &mut AppState, i, _| {
            s.export_output.sharpen_mode = i.min(SHARPEN_SEGMENTS.len() - 1);
        })
        .build(k);

    let summary = match ui.resolve() {
        Ok(o) => match o.scale {
            Some((sc, up)) => {
                let [w, h] = s
                    .recipe
                    .geometry
                    .cropped_output_size(s.image.width, s.image.height);
                let (ow, oh) = sc.target_size(w, h, up);
                format!("{} → {ow}×{oh} px", sc.label())
            }
            None => "Each recipe keeps its own size".to_owned(),
        },
        Err(e) => e,
    };

    let mut card = col()
        .key("export-output-card")
        .w_full()
        .px(space::XXL)
        .py(space::XL)
        .gap(space::MD)
        .radius(k.radius.lg)
        .continuous_corners()
        .fill(k.c.bg_base)
        .border(border::REGULAR, k.c.border_base)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Output Scaling & Sharpening")
                        .font(ty::dialog_title(k))
                        .color(k.c.text_base),
                )
                .child(
                    text(summary)
                        .font(ty::mono_compact(k))
                        .color(k.c.text_accent),
                ),
        )
        .child(Divider::horizontal().build(k))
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
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Capture One scaling; never upscales unless allowed")
                                .font(ty::caption(k))
                                .color(k.c.text_muted),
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
                .child(text("×").font(ty::control_label(k)).color(k.c.text_muted))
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
                                .color(k.c.text_muted),
                        )
                        .child(
                            Switch::new(ui.allow_upscale)
                                .label("Allow upscaling")
                                .hide_label()
                                .on_toggle(|s: &mut AppState| {
                                    s.export_output.allow_upscale = !s.export_output.allow_upscale;
                                })
                                .build(k),
                        ),
                ),
        );
    }

    card = card
        .child(Divider::horizontal().build(k))
        .child(setting_row(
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
                    .child(text("cm").font(ty::caption(k)).color(k.c.text_muted))
                    .child(value_input(
                        k,
                        &ui.print_ppi,
                        "Print resolution ppi",
                        "300",
                        |s| &mut s.export_output.print_ppi,
                    ))
                    .child(text("ppi").font(ty::caption(k)).color(k.c.text_muted)),
            );
        }
        card = card.child(r);
    }

    card.child(Divider::horizontal().build(k))
        .child(setting_row(
            k,
            "Embed ICC Profile",
            "Tags files with their color space (kept even when stripping metadata)",
            Switch::new(ui.embed_icc)
                .label("Embed ICC profile")
                .hide_label()
                .on_toggle(|s: &mut AppState| {
                    s.export_output.embed_icc = !s.export_output.embed_icc;
                })
                .build(k),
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
    }
}
