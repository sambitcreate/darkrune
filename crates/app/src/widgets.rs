//! Pro Capture One / Lightroom darkroom inspector widgets styled exclusively with
//! centralized Anomaly OpenCode tokens (`crate::tokens`).

use std::cell::Cell;

use darkrune_core::{
    ADVANCED_COLOR_SLICE_COUNT, ALL_CLIPBOARD_GROUPS, BUILTIN_CAMERA_PROFILES, BlackAndWhiteParams,
    ClarityMethod, ColorEditorSlice, ColorWheel, CompositionGrid, CropAspect,
    DEFAULT_CAMERA_PROFILE, DEFAULT_PROFILE_STRENGTH, DevelopRecipe, FilmCurve, FilmNegativeParams,
    GrainType, HISTOGRAM_BINS, HSL_BAND_COUNT, HSL_BAND_NAMES, InspectorSide, LensParams,
    LevelsParams, MonotonicSpline, ProcessingMode, ProfileCategory, SkinToneParams, ToneCurves,
    ToolCardId, VignetteMethod, WbPreset, canonical_profile_id, default_curve_points,
    linear_to_srgb, temperature_to_kelvin,
};
use rune::{
    Color, Cursor, Drag, El, Haptic, Icon, Key, KeyEvent, LineCap, Phase, Shape, Tx, col, el, icon,
    row, text, text_input,
};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::capsule_slider::capsule_slider_el;
use crate::color_wheel_tex::{
    hsv_to_rgb, pointer_to_wheel_xy, wheel_pixels, wheel_puck_color, wheel_xy_to_point,
};
pub(crate) use crate::info_popover::{floating_info_popover, info_badge};
use crate::state::{
    AppState, ColorBalanceView, ColorEditorMode, CurveChannel, InfoTip, InspectorTab,
    LevelsChannel, descriptor_default, descriptor_range, scalar_default, scalar_range,
};
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::appearance::CardSurface;
use crate::ui::lighting::{MARK_CARD, MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    ICON_EDIT_PENCIL, ICON_PLUS, ICON_SUN, InspectorNavStyle, RailItem, SpectralSlider,
    StudioButton, StudioButtonVariant, StudioIconButton, StudioSegment, StudioSegmented,
    StudioSlider, StudioSwitch, StudioTheme, VERTICAL_RAIL_W, VerticalIconRail,
    collapsible_studio_card, studio_card, studio_disclosure_row, studio_text_field_compact,
};
use crate::workspace_actions::workspace_icon;
use crate::workspace_state::ActiveInspectorPanel;

/// Bespoke 16×16 vector icons for the right-edge `VerticalIconRail` inspector tabs.
static ICON_RAIL_COLOR: Icon = Icon {
    name: "rail-color",
    view: 16.0,
    body: r#"<circle cx="8" cy="5.5" r="3.2" stroke="currentColor" stroke-width="1.35" fill="none"/><circle cx="5.7" cy="9.8" r="3.2" stroke="currentColor" stroke-width="1.35" fill="none"/><circle cx="10.3" cy="9.8" r="3.2" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
};
static ICON_RAIL_DETAIL: Icon = Icon {
    name: "rail-detail",
    view: 16.0,
    body: r#"<path d="M8 2.2 13.8 13H2.2L8 2.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><path d="M8 6.4v4.2" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
};
static ICON_RAIL_CROP: Icon = Icon {
    name: "rail-crop",
    view: 16.0,
    body: r#"<path d="M4.5 2v9.5H14M2 4.5h9.5V14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_RAIL_LAYERS: Icon = Icon {
    name: "rail-layers",
    view: 16.0,
    body: r#"<path d="M8 2.4 13.8 5.6 8 8.8 2.2 5.6 8 2.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><path d="M2.2 8.4 8 11.6 13.8 8.4M2.2 11 8 14.2 13.8 11" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_RAIL_STYLE: Icon = Icon {
    name: "rail-style",
    view: 16.0,
    body: r#"<path d="M8 2.2 9.4 6.2 13.6 7.5 9.4 8.8 8 12.8 6.6 8.8 2.4 7.5 6.6 6.2 8 2.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};

thread_local! {
    /// Width delta (`content_col_w - size::INSPECTOR_W`) while building `right_inspector`,
    /// subtracting the right-edge `VerticalIconRail` width when `InspectorNavStyle::Rail` is active
    /// so sliders, histogram, levels strip, color wheels, and tone curve fit cleanly with zero overflow.
    static ACTIVE_INSPECTOR_DELTA: Cell<f32> = const { Cell::new(0.0) };
}

struct InspectorDeltaGuard(f32);

impl InspectorDeltaGuard {
    fn enter(inspector_w: f32, rail_w: f32) -> Self {
        let prev = ACTIVE_INSPECTOR_DELTA.replace(inspector_w - rail_w - size::INSPECTOR_W);
        Self(prev)
    }
}

impl Drop for InspectorDeltaGuard {
    fn drop(&mut self) {
        ACTIVE_INSPECTOR_DELTA.set(self.0);
    }
}

/// Inner content width of a standard inspector card for the active `inspector_w`.
#[inline]
pub(crate) fn active_card_inner_w() -> f32 {
    (size::CARD_INNER_W + ACTIVE_INSPECTOR_DELTA.get()).max(180.0)
}

/// Responsive 3-way color wheel diameter scaled to `active_card_inner_w()`:
/// fits 3 wheels cleanly at `320pt` (`84pt` without rail, `65pt` with rail) and grows to `128pt` at `540pt`.
#[inline]
fn three_way_wheel_diameter() -> f32 {
    ((active_card_inner_w() - space::SM * 2.0) / 3.0).clamp(64.0, 128.0)
}

#[inline]
pub(crate) fn scaled_card_w(base_w: f32) -> f32 {
    (base_w + ACTIVE_INSPECTOR_DELTA.get()).max(120.0)
}

/// Slim collapsible `24pt` Studio Scope strip (`Scope ▸` + live `BLK` / `WHT` clipping pills)
/// that expands on click to reveal the full RGB + Luminance waveform histogram.
pub fn studio_mini_histogram(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let scope_open = s.studio_scope_open;
    let shadow_clip = s.histogram.shadow_clip_pct;
    let highlight_clip = s.histogram.highlight_clip_pct;
    let clip_warn_on = s.camera.exposure_warning;
    let blk_alert = shadow_clip > 0.5 || clip_warn_on;
    let wht_alert = highlight_clip > 0.5 || clip_warn_on;
    let blk_color = if blk_alert {
        k.c.info.fg
    } else {
        theme.ink_faint
    };
    let wht_color = if wht_alert {
        theme.danger
    } else {
        theme.ink_faint
    };

    let clip_pill =
        |key: &'static str, aria: &'static str, label: String, fg: Color, alert: bool| {
            row()
                .key(key)
                .role("button")
                .label(aria)
                .focusable(true)
                .h(18.0)
                .px(space::XS)
                .items_center()
                .radius(theme.thumb_radius)
                .continuous_corners()
                .fill(if alert {
                    fg.alpha(0.14)
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    border::HAIRLINE,
                    if alert {
                        fg.alpha(0.35)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover(theme.recessed_hover)
                .help("Toggle Exposure & Shadow Clipping Warning (⌘E)")
                .mark(MARK_CONTROL)
                .child(text(label).font(ty::mono_micro(k)).color(fg))
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.toggle_exposure_warning_tx(tx))
        };

    let toggle_btn = row()
        .key("btn-studio-scope-toggle")
        .role("button")
        .label(if scope_open {
            "Collapse RGB Scope"
        } else {
            "Expand RGB Scope"
        })
        .expanded(scope_open)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(20.0)
        .px(space::XS)
        .items_center()
        .gap(space::XS)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .hover(theme.recessed_hover)
        .mark(MARK_CONTROL)
        .help("Click to expand or collapse the live RGB waveform scope")
        .child(
            text(if scope_open { "Scope ▾" } else { "Scope ▸" })
                .font(ty::mono_compact(k))
                .color(if scope_open {
                    theme.ink
                } else {
                    theme.ink_muted
                }),
        )
        .on_press(|s: &mut AppState| {
            s.studio_scope_open = !s.studio_scope_open;
            s.bump_inspector_rev();
        });

    let header_strip = row()
        .w_full()
        .h(24.0)
        .px(space::SM)
        .items_center()
        .justify_between()
        .gap(space::XS)
        .child(toggle_btn)
        .child(
            row()
                .items_center()
                .gap(space::XS)
                .child(clip_pill(
                    "btn-studio-clip-blk",
                    "Toggle shadow clipping warning",
                    format!("BLK {shadow_clip:.1}%"),
                    blk_color,
                    blk_alert,
                ))
                .child(clip_pill(
                    "btn-studio-clip-wht",
                    "Toggle highlight clipping warning",
                    format!("WHT {highlight_clip:.1}%"),
                    wht_color,
                    wht_alert,
                )),
        );

    let mut container = theme
        .apply_card_surface(col().key("studio-mini-histogram").w_full())
        .mark(MARK_CARD)
        .child(header_strip);

    if scope_open {
        let plot_w = (active_card_inner_w() + (space::CARD_PAD - space::SM) * 2.0).max(160.0);
        let plot_h = 36.0;
        let plot = rune::region_with(
            "studio-mini-hist-plot",
            (
                s.ui_inspector_rev,
                (plot_w * 10.0) as u32,
                theme.dark,
                s.appearance.roundness,
            ),
            || {
                let step = plot_w / (HISTOGRAM_BINS.saturating_sub(1).max(1)) as f32;
                let build_area = |bins: &[f32; HISTOGRAM_BINS]| -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
                    let mut line = Vec::with_capacity(HISTOGRAM_BINS);
                    let mut poly = Vec::with_capacity(HISTOGRAM_BINS + 2);
                    poly.push([0.0, plot_h]);
                    for (i, &val) in bins.iter().enumerate() {
                        let x = i as f32 * step;
                        let y = plot_h - (val.clamp(0.0, 1.0) * (plot_h - 2.0));
                        line.push([x, y]);
                        poly.push([x, y]);
                    }
                    poly.push([plot_w, plot_h]);
                    (poly, line)
                };

                let (l_poly, l_line) = build_area(&s.histogram.luma);
                let (r_poly, r_line) = build_area(&s.histogram.r);
                let (g_poly, g_line) = build_area(&s.histogram.g);
                let (b_poly, b_line) = build_area(&s.histogram.b);

                let mut shape = Shape::new().view_box(plot_w, plot_h);
                for q in 1..4 {
                    let gx = plot_w * (q as f32 * 0.25);
                    shape = shape.line(
                        [gx, 1.0],
                        [gx, plot_h],
                        border::HAIRLINE,
                        LineCap::Butt,
                        theme.divider,
                    );
                }
                shape = shape
                    .fill(l_poly, theme.hist_luma_fill)
                    .fill(r_poly, color::hist_r_fill())
                    .fill(g_poly, color::hist_g_fill())
                    .fill(b_poly, color::hist_b_fill())
                    .stroke(r_line, border::HAIRLINE, color::hist_r_stroke())
                    .stroke(g_line, border::HAIRLINE, color::hist_g_stroke())
                    .stroke(b_line, border::HAIRLINE, color::hist_b_stroke())
                    .stroke(l_line, border::REGULAR, theme.hist_luma_stroke);

                el().key("studio-mini-hist-canvas")
                    .w_full()
                    .h(plot_h)
                    .radius(theme.thumb_radius)
                    .continuous_corners()
                    .fill(theme.recessed_bg)
                    .border(border::HAIRLINE, theme.divider)
                    .mark(MARK_FLAT)
                    .shape(shape)
            },
        );
        container = container.child(col().w_full().px(space::SM).pb(space::SM).child(plot));
    }

    container
}

/// Pinned live RGB + Luminance histogram with shadow/highlight clipping telemetry
/// and a fixed-height live cursor `RGB • HSL • Lab` color readout footer.
pub fn histogram_panel(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let w = active_card_inner_w();
    let h = size::HISTOGRAM_H;

    let shadow_clip = s.histogram.shadow_clip_pct;
    let highlight_clip = s.histogram.highlight_clip_pct;
    let clip_warn_on = s.camera.exposure_warning;
    let blk_color = if shadow_clip > 0.5 || clip_warn_on {
        k.c.info.fg
    } else {
        theme.ink_muted
    };
    let wht_color = if highlight_clip > 0.5 || clip_warn_on {
        theme.danger
    } else {
        theme.ink_muted
    };

    let pin_btn = StudioIconButton::new(&icons::SELECT_ELEMENT, "Pin Color Readout Marker")
        .variant(StudioButtonVariant::Ghost)
        .active(s.readout_picker_active)
        .size_pt(size::MINI_AUTO_BTN, size::ICON_SM)
        .help("Click photo to pin live graded RGB/Lab readout markers (#1–#4)")
        .on_press_tx(|s: &mut AppState, tx| s.toggle_readout_picker_tx(tx))
        .build(theme);

    let hist_tip = InfoTip {
        title: "RGB & Luma Histogram",
        shortcut: Some("⌘E"),
        description: "Live 16-bit linear tonal distribution with clickable shadow (BLK) and highlight (WHT) clipping warning toggles plus hover RGB/HSL/Lab probe.",
        cli_key: "dr analyze <photo>  ·  MCP: darkrune_analyze_photo",
        tier: "Tier 0 · Scope",
    };

    let clip_pill = |key: &'static str, aria: &'static str, label: String, fg: Color| {
        el().key(key)
            .role("button")
            .label(aria)
            .focusable(true)
            .px(space::XS)
            .py(1.0)
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(if clip_warn_on {
                fg.alpha(0.14)
            } else {
                Color::TRANSPARENT
            })
            .hover(theme.recessed_hover)
            .help("Toggle Exposure & Shadow Clipping Warning (⌘E)")
            .mark(MARK_CONTROL)
            .child(text(label).font(ty::mono_compact(k)).color(fg))
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.toggle_exposure_warning_tx(tx))
    };

    let header = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    text("Histogram")
                        .font(ty::section_header(k))
                        .color(theme.ink),
                )
                .child(info_badge(
                    k,
                    hist_tip,
                    s.hovered_info.is_some_and(|h| h.title == hist_tip.title),
                )),
        )
        .child(
            row()
                .items_center()
                .gap(space::XS)
                .child(clip_pill(
                    "btn-hist-clip-blk",
                    "Toggle shadow clipping warning",
                    format!("BLK {shadow_clip:.1}%"),
                    blk_color,
                ))
                .child(clip_pill(
                    "btn-hist-clip-wht",
                    "Toggle highlight clipping warning",
                    format!("WHT {highlight_clip:.1}%"),
                    wht_color,
                ))
                .child(pin_btn),
        );

    let plot = rune::region_with(
        "histogram-plot",
        (
            s.ui_inspector_rev,
            (w * 10.0) as u32,
            theme.dark,
            s.appearance.roundness,
        ),
        || {
            let step = w / (HISTOGRAM_BINS.saturating_sub(1).max(1)) as f32;
            let build_area = |bins: &[f32; HISTOGRAM_BINS]| -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
                let mut line = Vec::with_capacity(HISTOGRAM_BINS);
                let mut poly = Vec::with_capacity(HISTOGRAM_BINS + 2);
                poly.push([0.0, h]);
                for (i, &val) in bins.iter().enumerate() {
                    let x = i as f32 * step;
                    let y = h - (val.clamp(0.0, 1.0) * (h - space::XS));
                    line.push([x, y]);
                    poly.push([x, y]);
                }
                poly.push([w, h]);
                (poly, line)
            };

            let (l_poly, l_line) = build_area(&s.histogram.luma);
            let (r_poly, r_line) = build_area(&s.histogram.r);
            let (g_poly, g_line) = build_area(&s.histogram.g);
            let (b_poly, b_line) = build_area(&s.histogram.b);

            let mut shape = Shape::new().view_box(w, h);
            for q in 1..4 {
                let gx = w * (q as f32 * 0.25);
                shape = shape.line(
                    [gx, space::XXS],
                    [gx, h],
                    border::HAIRLINE,
                    LineCap::Butt,
                    theme.divider,
                );
            }

            shape = shape
                .fill(l_poly, theme.hist_luma_fill)
                .fill(r_poly, color::hist_r_fill())
                .fill(g_poly, color::hist_g_fill())
                .fill(b_poly, color::hist_b_fill())
                .stroke(r_line, border::REGULAR, color::hist_r_stroke())
                .stroke(g_line, border::REGULAR, color::hist_g_stroke())
                .stroke(b_line, border::REGULAR, color::hist_b_stroke())
                .stroke(l_line, border::REGULAR, theme.hist_luma_stroke);

            el().key("histogram-canvas")
                .w_full()
                .h(h)
                .radius(theme.control_radius)
                .continuous_corners()
                .fill(theme.recessed_bg)
                .border(border::HAIRLINE, theme.divider)
                .mark(MARK_FLAT)
                .shape(shape)
        },
    );

    // Fixed-height 1-line color probe footer so hovering never causes layout jitter.
    let probe_footer = if let Some(c) = s.cursor_readout {
        let swatch = el()
            .size(size::PROBE_SWATCH, size::PROBE_SWATCH)
            .radius(radius::PROBE_SWATCH)
            .continuous_corners()
            .fill(tokens::srgb(
                c.rgb8[0] as f32 / 255.0,
                c.rgb8[1] as f32 / 255.0,
                c.rgb8[2] as f32 / 255.0,
            ))
            .border(border::HAIRLINE, theme.border_strong)
            .mark(MARK_FLAT)
            .a11y_hidden();
        let probe_font = ty::mono_probe(k);
        let secondary_readout = if s.probe_cmyk {
            crate::color_probe::cmyk_label(c.rgb8)
        } else {
            let lab_a = if c.lab[1].abs() < 0.5 { 0.0 } else { c.lab[1] };
            let lab_b = if c.lab[2].abs() < 0.5 { 0.0 } else { c.lab[2] };
            if w < 305.0 {
                format!(
                    "H {:.0}° {:.0} {:.0} · L {:.0} {:+.0} {:+.0}",
                    c.hsl[0], c.hsl[1], c.hsl[2], c.lab[0], lab_a, lab_b
                )
            } else {
                format!(
                    "HSL {:.0}° {:.0} {:.0} · Lab {:.0} {:+.0} {:+.0}",
                    c.hsl[0], c.hsl[1], c.hsl[2], c.lab[0], lab_a, lab_b
                )
            }
        };
        row()
            .key("color-probe-footer")
            .w_full()
            .h(size::PROBE_FOOTER_H)
            .items_center()
            .justify_between()
            .gap(space::XS)
            .child(
                row().items_center().gap(space::XS).child(swatch).child(
                    text(format!("RGB {} {} {}", c.rgb8[0], c.rgb8[1], c.rgb8[2]))
                        .font(probe_font)
                        .color(theme.ink),
                ),
            )
            .child(
                text(secondary_readout)
                    .font(probe_font)
                    .color(theme.ink_muted)
                    .min_w(0.0)
                    .shrink()
                    .truncate_fade(),
            )
    } else {
        row()
            .key("color-probe-footer")
            .w_full()
            .h(size::PROBE_FOOTER_H)
            .items_center()
            .justify_between()
            .gap(space::XS)
            .child(crate::color_probe::readout_mode_toggle(s, k))
            .child(
                text("Hover photo to sample")
                    .shrink()
                    .font(ty::caption(k))
                    .color(theme.ink_faint)
                    .truncate_fade(),
            )
    };

    let mut card = studio_card(theme, "histogram-card")
        .gap(space::ROW_GAP)
        .child(header)
        .child(plot)
        .child(probe_footer);

    if !s.pinned_readouts.is_empty() {
        let mut pins_col = col()
            .key("pinned-readouts-list")
            .w_full()
            .gap(space::XXS)
            .pt(space::XXS)
            .border_sides(
                [border::HAIRLINE, border::NONE, border::NONE, border::NONE],
                k.c.border_muted,
            );
        for (idx, pin) in s.pinned_readouts.iter().enumerate() {
            let live = s.evaluate_pinned_readout(pin);
            let swatch = el()
                .size(size::PROBE_SWATCH, size::PROBE_SWATCH)
                .radius(radius::PROBE_SWATCH)
                .continuous_corners()
                .fill(tokens::srgb(
                    live.rgb8[0] as f32 / 255.0,
                    live.rgb8[1] as f32 / 255.0,
                    live.rgb8[2] as f32 / 255.0,
                ))
                .border(border::HAIRLINE, theme.border_strong)
                .mark(MARK_FLAT)
                .a11y_hidden();
            let pin_row = row()
                .key(format!("pin-readout-row-{idx}"))
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::XS)
                .child(
                    row()
                        .items_center()
                        .gap(space::XS)
                        .child(
                            text(format!("#{}", idx + 1))
                                .font(ty::mono_probe(k))
                                .color(color::pin_marker_ring()),
                        )
                        .child(swatch)
                        .child(
                            text(format!(
                                "{:>3} {:>3} {:>3}",
                                live.rgb8[0], live.rgb8[1], live.rgb8[2]
                            ))
                            .font(ty::mono_probe(k))
                            .color(k.c.text_base),
                        ),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::XS)
                        .child(
                            text(format!(
                                "Lab {:.0} {:+.0} {:+.0}",
                                live.lab[0],
                                if live.lab[1].abs() < 0.5 {
                                    0.0
                                } else {
                                    live.lab[1]
                                },
                                if live.lab[2].abs() < 0.5 {
                                    0.0
                                } else {
                                    live.lab[2]
                                }
                            ))
                            .font(ty::mono_probe(k))
                            .color(k.c.text_muted),
                        )
                        .child(
                            el().key(format!("pin-rm-{idx}"))
                                .role("button")
                                .label(format!("Remove pinned readout #{}", idx + 1))
                                .px(space::XXS)
                                .child(
                                    icon(&icons::CLOSE, size::ICON_XS)
                                        .color(k.c.text_faint)
                                        .a11y_hidden(),
                                )
                                .on_press(move |s: &mut AppState| {
                                    if idx < s.pinned_readouts.len() {
                                        s.pinned_readouts.remove(idx);
                                    }
                                }),
                        ),
                );
            pins_col = pins_col.child(pin_row);
        }
        card = card.child(pins_col);
    }

    card
}

/// Reusable inline Tier 1 `Advanced ▸` progressive disclosure toggle row.
/// Displays an accent modified-count pill whenever hidden Tier 1 controls are non-default.
#[allow(clippy::too_many_arguments)]
pub(crate) fn advanced_disclosure_row(
    _k: &Kit,
    key: &'static str,
    label: &'static str,
    is_open: bool,
    modified_count: usize,
    total_count: usize,
    on_toggle: fn(&mut AppState),
) -> El {
    let theme = tokens::active_theme();
    studio_disclosure_row(
        theme,
        key,
        label,
        is_open,
        modified_count,
        total_count,
        on_toggle,
    )
}

/// Collapsible dual Light/Dark Studio tool card with spring-rotating disclosure chevron,
/// uppercase title, subtle modified indicator dot, trailing `ⓘ` hover info badge, and
/// compact right-aligned actions.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collapsible_section_card(
    k: &Kit,
    key: &'static str,
    title: &'static str,
    open: bool,
    modified: bool,
    on_toggle: fn(&mut AppState),
    hovered_info: Option<InfoTip>,
    info: InfoTip,
    header_actions: Option<El>,
    content: El,
) -> El {
    let theme = tokens::active_theme();
    let badge = info_badge(k, info, hovered_info.is_some_and(|h| h.title == info.title));
    collapsible_studio_card(
        theme,
        key,
        title,
        open,
        modified,
        on_toggle,
        Some(badge),
        header_actions,
        content,
    )
}

/// Applies a calm, surface-aware border to recessed/active inspector pills so Shadow mode
/// avoids noisy box-in-box hairlines while Outline and Filled modes stay crisp.
#[inline]
pub(crate) fn apply_calm_pill_border(el: El, theme: &StudioTheme, active: bool) -> El {
    let border_spec = if active {
        match theme.cfg.card_surface {
            CardSurface::Outline => Some((border::REGULAR, theme.accent.alpha(0.55))),
            CardSurface::Filled | CardSurface::Shadow => {
                Some((border::HAIRLINE, theme.accent.alpha(0.38)))
            }
        }
    } else {
        match theme.cfg.card_surface {
            CardSurface::Shadow => None,
            CardSurface::Filled => Some((border::HAIRLINE, theme.divider)),
            CardSurface::Outline => Some((border::HAIRLINE, theme.border_strong)),
        }
    };
    if let Some((bw, bc)) = border_spec {
        el.border(bw, bc)
    } else {
        el
    }
}

pub(crate) fn mini_reset_btn(
    _k: &Kit,
    label: &'static str,
    disabled: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let theme = tokens::active_theme();
    StudioIconButton::new(&icons::OUTLINE_RESET, label)
        .variant(StudioButtonVariant::Ghost)
        .size_pt(size::MINI_AUTO_BTN, size::ICON_SM)
        .disabled(disabled)
        .help(label)
        .on_press_tx(on_press)
        .build(theme)
}

/// Capture One-style compact `A` (Auto) pill button for tool card headers.
fn mini_auto_btn(
    k: &Kit,
    key: &'static str,
    help: &'static str,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let theme = tokens::active_theme();
    apply_calm_pill_border(
        row()
            .key(key)
            .role("button")
            .label(help)
            .help(help)
            .focusable(true)
            .press_scale(0.94)
            .size(size::MINI_AUTO_BTN, size::MINI_AUTO_BTN)
            .center()
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .hover(theme.recessed_hover)
            .mark(MARK_CONTROL)
            .child(text("A").font(ty::badge_label(k)).color(theme.ink_muted))
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                on_press(s, tx);
            }),
        theme,
        false,
    )
}

/// Unified Studio photographic slider adapting live to `SliderStyle` (`Capsule`, `Paddle`, `ThinRing`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn develop_slider_inner(
    k: &Kit,
    key: impl Into<String>,
    label: &'static str,
    dot_color: Option<Color>,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    value_fmt: String,
    reset_val: f32,
    refresh_histogram: bool,
    setter: impl Fn(&mut DevelopRecipe, f32) + Copy + 'static,
) -> El {
    develop_slider_sized(
        k,
        key,
        label,
        dot_color,
        size::CARD_INNER_W,
        value,
        range,
        value_fmt,
        reset_val,
        refresh_histogram,
        setter,
    )
}

/// Width-parameterized Studio slider for nested sub-cards (e.g. Combine Masks) adapting live
/// to `SliderStyle` (`Capsule`, `Paddle`, `ThinRing`) and active inspector/rail width.
#[allow(clippy::too_many_arguments)]
pub(crate) fn develop_slider_sized(
    _k: &Kit,
    key: impl Into<String>,
    label: &'static str,
    dot_color: Option<Color>,
    width: f32,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    value_fmt: String,
    reset_val: f32,
    refresh_histogram: bool,
    setter: impl Fn(&mut DevelopRecipe, f32) + Copy + 'static,
) -> El {
    let theme = tokens::active_theme();
    StudioSlider::new(key, label, value, range, value_fmt)
        .dot_color(dot_color)
        .reset_val(reset_val)
        .width(scaled_card_w(width))
        .coalesce_recipe_undo(true)
        .on_change(move |s, v, done, tx| {
            if refresh_histogram {
                s.update_slider_tx(done, tx, |r| setter(r, v));
            } else {
                s.update_geometry_slider_tx(done, tx, |r| setter(r, v));
            }
        })
        .build(theme)
}

/// Registry-backed Scrubbable Capsule slider whose bounds and default come directly from
/// `darkrune_core::SCALAR_PARAMS`.
#[allow(clippy::too_many_arguments)]
fn develop_scalar_slider(
    k: &Kit,
    key: &'static str,
    param_id: &'static str,
    label: &'static str,
    value: f32,
    value_fmt: String,
    setter: fn(&mut DevelopRecipe, f32),
) -> El {
    develop_slider_inner(
        k,
        key,
        label,
        None,
        value,
        scalar_range(param_id),
        value_fmt,
        scalar_default(param_id),
        true,
        setter,
    )
}

fn channel_color(ch: CurveChannel, k: &Kit) -> Color {
    match ch {
        CurveChannel::Rgb => color::channel_rgb(),
        CurveChannel::Luma => k.c.text_base,
        CurveChannel::Red => color::channel_red(),
        CurveChannel::Green => color::channel_green(),
        CurveChannel::Blue => color::channel_blue(),
    }
}

fn levels_channel_dot(ch: LevelsChannel, k: &Kit) -> Color {
    match ch {
        LevelsChannel::Rgb => k.c.text_base,
        LevelsChannel::Red => color::channel_red(),
        LevelsChannel::Green => color::channel_green(),
        LevelsChannel::Blue => color::channel_blue(),
    }
}

/// Interactive Capture One-style Levels card with `RGB | R | G | B` channel tabs,
/// per-channel colored histogram overlay, shadow/midtone/highlight ticks, Auto Levels (`A`),
/// and Input/Output Scrubbable Capsules.
pub(crate) fn levels_section(s: &AppState, k: &Kit) -> El {
    let lv_all = s.recipe.levels.sanitized();
    let active_ch = s.levels_channel;
    let ch_lv = active_ch.channel(&lv_all);
    let w = active_card_inner_w();
    let h = size::LEVELS_STRIP_H;
    let step = w / (HISTOGRAM_BINS.saturating_sub(1).max(1)) as f32;

    let (bins, fill_col, stroke_col) = match active_ch {
        LevelsChannel::Rgb => (
            &s.histogram.luma,
            color::levels_hist_fill(k),
            color::levels_hist_stroke(k),
        ),
        LevelsChannel::Red => (&s.histogram.r, color::hist_r_fill(), color::hist_r_stroke()),
        LevelsChannel::Green => (&s.histogram.g, color::hist_g_fill(), color::hist_g_stroke()),
        LevelsChannel::Blue => (&s.histogram.b, color::hist_b_fill(), color::hist_b_stroke()),
    };

    let mut line = Vec::with_capacity(HISTOGRAM_BINS);
    let mut poly = Vec::with_capacity(HISTOGRAM_BINS + 2);
    poly.push([0.0, h]);
    for (i, &val) in bins.iter().enumerate() {
        let pt = [i as f32 * step, h - val.clamp(0.0, 1.0) * (h - space::XS)];
        line.push(pt);
        poly.push(pt);
    }
    poly.push([w, h]);

    let bx = ch_lv.in_black * w;
    let wx = ch_lv.in_white * w;
    let mx = bx + (wx - bx) * (0.5 - ch_lv.in_mid * 0.35).clamp(0.05, 0.95);

    let shape = Shape::new()
        .view_box(w, h)
        .fill(poly, fill_col)
        .stroke(line, border::REGULAR, stroke_col)
        .line(
            [bx, 0.0],
            [bx, h],
            border::ACTIVE,
            LineCap::Butt,
            k.c.info.fg,
        )
        .line(
            [mx, space::XXS],
            [mx, h],
            border::REGULAR,
            LineCap::Butt,
            k.c.text_muted,
        )
        .line(
            [wx, 0.0],
            [wx, h],
            border::ACTIVE,
            LineCap::Butt,
            k.c.text_accent,
        );

    let theme = tokens::active_theme();
    let strip = el()
        .key("levels-strip")
        .w(w)
        .h(h)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.divider)
        .mark(MARK_FLAT)
        .shape(shape);

    // Channel switcher (`RGB | R | G | B`) with active dot and per-channel modified cue.
    let mut ch_row = row()
        .key("levels-channels")
        .role("radiogroup")
        .label("Levels channel")
        .w_full()
        .gap(space::XS);
    for ch_opt in LevelsChannel::ALL {
        let active = ch_opt == active_ch;
        let ch_modified = ch_opt.is_modified(&lv_all);
        let dot_col = levels_channel_dot(ch_opt, k);
        let mut pill = apply_calm_pill_border(
            row()
                .key(format!("lvl-ch-{}", ch_opt.short_label()))
                .role("radio")
                .label(format!("{} levels channel", ch_opt.label()))
                .checked(active)
                .focusable(true)
                .press_scale(0.97)
                .grow(1.0)
                .min_w(0.0)
                .h(size::PILL_H)
                .center()
                .gap(space::TIGHT)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(if active {
                    theme.accent_soft
                } else {
                    theme.recessed_bg
                })
                .hover(if active {
                    theme.accent_soft
                } else {
                    theme.recessed_hover
                })
                .mark(if active { MARK_PILL } else { MARK_CONTROL })
                .child(
                    el().size(size::CHANNEL_DOT, size::CHANNEL_DOT)
                        .radius(radius::circle(size::CHANNEL_DOT))
                        .fill(dot_col)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(ch_opt.short_label())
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
                ),
            theme,
            active,
        );
        if ch_modified {
            pill = pill.child(
                el().pin(Some(space::XL), None, Some(space::XL), Some(space::MICRO))
                    .h(space::XXS)
                    .radius(space::MICRO)
                    .fill(color::levels_modified_bar())
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }
        ch_row = ch_row.child(pill.on_press(move |s: &mut AppState| {
            s.levels_channel = ch_opt;
        }));
    }

    let ch_tag = active_ch.short_label();
    let out_mod_count =
        usize::from(ch_lv.out_black > 0.005) + usize::from((1.0 - ch_lv.out_white).abs() > 0.005);

    let mut controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(ch_row)
        .child(strip)
        .child(develop_slider_inner(
            k,
            format!("sl-lvl-{ch_tag}-in-black"),
            "In Shadow",
            None,
            ch_lv.in_black,
            0.0..=0.95,
            format!("{:.0}", ch_lv.in_black * 255.0),
            0.0,
            true,
            move |rec, v| active_ch.set_in_black(&mut rec.levels, v),
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-lvl-{ch_tag}-in-mid"),
            "In Midtone",
            None,
            ch_lv.in_mid,
            -1.0..=1.0,
            format!("{:+.0}", ch_lv.in_mid * 100.0),
            0.0,
            true,
            move |rec, v| active_ch.set_in_mid(&mut rec.levels, v),
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-lvl-{ch_tag}-in-white"),
            "In Highlight",
            None,
            ch_lv.in_white,
            0.05..=1.0,
            format!("{:.0}", ch_lv.in_white * 255.0),
            1.0,
            true,
            move |rec, v| active_ch.set_in_white(&mut rec.levels, v),
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-levels-output",
            "Output Levels",
            s.levels_advanced_open,
            out_mod_count,
            2,
            |s| s.levels_advanced_open = !s.levels_advanced_open,
        ));

    if s.levels_advanced_open {
        controls = controls
            .child(develop_slider_inner(
                k,
                format!("sl-lvl-{ch_tag}-out-black"),
                "Out Shadow",
                None,
                ch_lv.out_black,
                0.0..=1.0,
                format!("{:.0}", ch_lv.out_black * 255.0),
                0.0,
                true,
                move |rec, v| active_ch.set_out_black(&mut rec.levels, v),
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-lvl-{ch_tag}-out-white"),
                "Out Highlight",
                None,
                ch_lv.out_white,
                0.0..=1.0,
                format!("{:.0}", ch_lv.out_white * 255.0),
                1.0,
                true,
                move |rec, v| active_ch.set_out_white(&mut rec.levels, v),
            ));
    }

    let controls = controls.child(crate::tool_presets_ui::levels_presets_block(s, k));

    let actions = row()
        .items_center()
        .gap(space::XS)
        .child(crate::smart_ui::levels_picker_btn(s, k, false))
        .child(crate::smart_ui::levels_picker_btn(s, k, true))
        .child(mini_auto_btn(
            k,
            "btn-auto-levels",
            "Auto Levels (0.1% clip)",
            |s, tx| s.auto_levels_tx(tx),
        ))
        .child(mini_reset_btn(
            k,
            "Reset Levels",
            lv_all.is_identity(),
            |s, tx| {
                s.update_slider_tx(true, tx, |rec| rec.levels = LevelsParams::default());
            },
        ));

    collapsible_section_card(
        k,
        "sec-levels",
        "Levels",
        s.levels_open,
        !lv_all.is_identity(),
        |s| s.toggle_tool_card_open(ToolCardId::Levels),
        s.hovered_info,
        InfoTip {
            title: "Per-Channel Levels",
            shortcut: None,
            description: "Remaps black, midtone gamma, and white points across RGB or individual R/G/B channels. Click A for 0.1% Auto Levels.",
            cli_key: "levels.{in_black,in_mid,in_white,out_black,out_white}",
            tier: "Tier 1 · Levels",
        },
        Some(actions),
        controls,
    )
}

/// Interactive Tone Curve Editor with Fritsch-Carlson monotonic cubic spline preview,
/// Luma / R / G / B channel switcher, background histogram silhouette, and draggable handles.
pub(crate) fn tone_curve_editor(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let cw = active_card_inner_w();
    let ch = size::CURVE_H;
    let active_ch = s.curve_channel;
    let active_pts = active_ch.points(&s.recipe.curves);
    let active_color = channel_color(active_ch, k);

    let plot_layer = rune::region_with(
        "tone-curve-plot",
        (
            s.ui_inspector_rev,
            active_ch as u8,
            (cw * 10.0) as u32,
            theme.dark,
        ),
        || {
            let mut shape = Shape::new().view_box(cw, ch);

            let step = cw / (HISTOGRAM_BINS.saturating_sub(1).max(1)) as f32;
            let mut hist_poly = Vec::with_capacity(HISTOGRAM_BINS + 2);
            hist_poly.push([0.0, ch]);
            for (i, &val) in s.histogram.luma.iter().enumerate() {
                hist_poly.push([i as f32 * step, ch - val.clamp(0.0, 1.0) * (ch * 0.72)]);
            }
            hist_poly.push([cw, ch]);
            shape = shape.fill(hist_poly, color::curve_bg_hist(k));

            for i in 1..4 {
                let f = i as f32 * 0.25;
                shape = shape
                    .line(
                        [cw * f, 0.0],
                        [cw * f, ch],
                        border::HAIRLINE,
                        LineCap::Butt,
                        k.c.border_muted,
                    )
                    .line(
                        [0.0, ch * f],
                        [cw, ch * f],
                        border::HAIRLINE,
                        LineCap::Butt,
                        k.c.border_muted,
                    );
            }

            shape = shape.line(
                [0.0, ch],
                [cw, 0.0],
                border::THIN,
                LineCap::Butt,
                k.c.border_base,
            );

            for other in CurveChannel::ALL {
                if other == active_ch {
                    continue;
                }
                let pts = other.points(&s.recipe.curves);
                if pts.len() == 2 && pts[0] == [0.0, 0.0] && pts[1] == [1.0, 1.0] {
                    continue;
                }
                let spline = MonotonicSpline::from_points(pts);
                let sampled: Vec<[f32; 2]> = (0..=48)
                    .map(|i| {
                        let x = i as f32 / 48.0;
                        let y = spline.eval(x);
                        [x * cw, (1.0 - y) * ch]
                    })
                    .collect();
                shape = shape.stroke(
                    sampled,
                    border::CURVE_GHOST,
                    color::curve_ghost(channel_color(other, k)),
                );
            }

            let active_spline = MonotonicSpline::from_points(active_pts);
            let spline_pts: Vec<[f32; 2]> = (0..=64)
                .map(|i| {
                    let x = i as f32 / 64.0;
                    let y = active_spline.eval(x);
                    [x * cw, (1.0 - y) * ch]
                })
                .collect();
            shape = shape.stroke(spline_pts, border::CURVE_ACTIVE, active_color);

            el().key("tone-curve-shape")
                .absolute(0.0, 0.0)
                .size(cw, ch)
                .shape(shape)
                .a11y_hidden()
        },
    );

    // Capture One Pro live orange vertical tonal indicator tracking hovered canvas pixel luminance.
    let probe_overlay = s.cursor_readout.map(|readout| {
        let px_norm = active_ch.probe_tone(&readout);
        let py_norm = ToneCurves::evaluate_channel(active_pts, px_norm).clamp(0.0, 1.0);
        let ix = (px_norm * cw).clamp(1.0, cw - 1.0);
        let iy = ((1.0 - py_norm) * ch).clamp(1.0, ch - 1.0);
        (ix, iy)
    });

    let mut canvas_box = el()
        .key("tone-curve-canvas")
        .role("group")
        .label(format!("{} tone curve graph", active_ch.label()))
        .w(cw)
        .h(ch)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.divider)
        .mark(MARK_FLAT)
        .cursor(Cursor::Crosshair)
        .child(plot_layer)
        .on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            let nx = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            let ny = (1.0 - d.y / d.h.max(1.0)).clamp(0.0, 1.0);
            let ch_sel = s.curve_channel;

            match d.phase {
                Phase::Down => {
                    if d.clicks >= 2 {
                        let pts = ch_sel.points(&s.recipe.curves);
                        let mut best: Option<(usize, f32)> = None;
                        for (idx, p) in pts.iter().enumerate() {
                            let px = p[0] * d.w;
                            let py = (1.0 - p[1]) * d.h;
                            let dist = (px - d.x).hypot(py - d.y);
                            if dist <= 14.0 && best.is_none_or(|(_, bd)| dist < bd) {
                                best = Some((idx, dist));
                            }
                        }
                        let remove_idx = best
                            .map(|(idx, _)| idx)
                            .filter(|&idx| idx > 0 && idx + 1 < pts.len());
                        if let Some(idx) = remove_idx {
                            let prev = s
                                .drag_undo_snapshot
                                .take()
                                .unwrap_or_else(|| s.recipe.clone());
                            ch_sel.points_mut(&mut s.recipe.curves).remove(idx);
                            s.dragging_curve_pt = None;
                            s.recipe.preset_name = None;
                            s.catalog.update_active_recipe(s.recipe.clone());
                            if prev != s.recipe {
                                s.history.push(prev);
                            }
                            s.recompute_histogram();
                            s.sync_window_state(tx);
                        } else {
                            s.dragging_curve_pt = None;
                        }
                        return;
                    }
                    if s.drag_undo_snapshot.is_none() {
                        s.drag_undo_snapshot = Some(s.recipe.clone());
                    }
                    let pts = ch_sel.points_mut(&mut s.recipe.curves);
                    let mut best: Option<(usize, f32)> = None;
                    for (idx, p) in pts.iter().enumerate() {
                        let px = p[0] * d.w;
                        let py = (1.0 - p[1]) * d.h;
                        let dist = (px - d.x).hypot(py - d.y);
                        if dist <= 14.0 && best.is_none_or(|(_, bd)| dist < bd) {
                            best = Some((idx, dist));
                        }
                    }
                    let grabbed = if let Some((idx, _)) = best {
                        Some(idx)
                    } else if pts.len() < 12 {
                        let nx_ins = nx.clamp(0.025, 0.975);
                        let insert_at = pts
                            .partition_point(|p| p[0] < nx_ins)
                            .clamp(1, pts.len().saturating_sub(1));
                        pts.insert(insert_at, [nx_ins, ny]);
                        Some(insert_at)
                    } else {
                        None
                    };
                    if let Some(idx) = grabbed {
                        s.dragging_curve_pt = Some(idx);
                        s.recipe.preset_name = None;
                        s.recompute_histogram();
                    } else {
                        s.dragging_curve_pt = None;
                        s.drag_undo_snapshot = None;
                    }
                }
                Phase::Move => {
                    if d.clicks >= 2 {
                        return;
                    }
                    if let Some(idx) = s.dragging_curve_pt {
                        let pts = ch_sel.points_mut(&mut s.recipe.curves);
                        if idx < pts.len() {
                            let last = pts.len().saturating_sub(1);
                            let clamped_x = if idx == 0 {
                                0.0
                            } else if idx == last {
                                1.0
                            } else {
                                let min_x = pts[idx - 1][0] + 0.025;
                                let max_x = pts[idx + 1][0] - 0.025;
                                nx.clamp(min_x, max_x.max(min_x))
                            };
                            pts[idx] = [clamped_x, ny];
                            s.recipe.preset_name = None;
                            s.recompute_histogram();
                            tx.instant();
                        }
                    }
                }
                Phase::Up => {
                    if d.clicks >= 2 {
                        s.dragging_curve_pt = None;
                        return;
                    }
                    s.dragging_curve_pt = None;
                    s.catalog.update_active_recipe(s.recipe.clone());
                    if let Some(prev) = s.drag_undo_snapshot.take()
                        && prev != s.recipe
                    {
                        s.history.push(prev);
                    }
                    s.sync_window_state(tx);
                }
            }
        });

    for (idx, &[px, py]) in active_pts.iter().enumerate() {
        let is_dragged = s.dragging_curve_pt == Some(idx);
        let pt_sz = if is_dragged {
            size::CURVE_PT_DRAG
        } else {
            size::CURVE_PT
        };
        let cx = (px * cw - pt_sz * 0.5).clamp(space::MICRO, cw - pt_sz - space::MICRO);
        let cy = ((1.0 - py) * ch - pt_sz * 0.5).clamp(space::MICRO, ch - pt_sz - space::MICRO);
        canvas_box = canvas_box.child(
            el().key(format!("curve-pt-{idx}"))
                .absolute(cx, cy)
                .size(pt_sz, pt_sz)
                .radius(radius::circle(pt_sz))
                .fill(if is_dragged {
                    active_color
                } else {
                    k.c.bg_base
                })
                .border(border::ACTIVE, active_color)
                .a11y_hidden(),
        );
    }

    if let Some((ix, iy)) = probe_overlay {
        let d_sz = size::CURVE_PROBE_DOT;
        canvas_box = canvas_box
            .child(
                el().key("curve-tonal-probe-line")
                    .absolute(
                        (ix - border::ACTIVE * 0.5).clamp(0.0, cw - border::ACTIVE),
                        0.0,
                    )
                    .size(border::ACTIVE, ch)
                    .fill(color::curve_tonal_indicator_line())
                    .a11y_hidden(),
            )
            .child(
                el().key("curve-tonal-probe-dot")
                    .absolute(
                        (ix - d_sz * 0.5).clamp(space::MICRO, cw - d_sz - space::MICRO),
                        (iy - d_sz * 0.5).clamp(space::MICRO, ch - d_sz - space::MICRO),
                    )
                    .size(d_sz, d_sz)
                    .radius(radius::circle(d_sz))
                    .fill(color::curve_tonal_indicator())
                    .border(border::REGULAR, k.c.bg_base)
                    .a11y_hidden(),
            );
    }

    let mut ch_row = row()
        .role("radiogroup")
        .label("Tone curve channel")
        .items_center()
        .gap(space::TINY);
    for ch_opt in CurveChannel::ALL {
        let active = ch_opt == active_ch;
        let dot_col = channel_color(ch_opt, k);
        let pill = apply_calm_pill_border(
            row()
                .key(format!("curve-ch-{}", ch_opt.short_label()))
                .role("radio")
                .label(format!("{} curve channel", ch_opt.label()))
                .checked(active)
                .focusable(true)
                .press_scale(0.97)
                .items_center()
                .gap(space::XS)
                .h(size::PILL_H)
                .px(space::SM)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(if active {
                    theme.accent_soft
                } else {
                    theme.recessed_bg
                })
                .hover(if active {
                    theme.accent_soft
                } else {
                    theme.recessed_hover
                })
                .mark(if active { MARK_PILL } else { MARK_CONTROL })
                .child(
                    el().size(size::CHANNEL_DOT, size::CHANNEL_DOT)
                        .radius(radius::circle(size::CHANNEL_DOT))
                        .fill(dot_col)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(ch_opt.short_label())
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
                ),
            theme,
            active,
        )
        .on_press(move |s: &mut AppState| {
            s.curve_channel = ch_opt;
            s.dragging_curve_pt = None;
        });
        ch_row = ch_row.child(pill);
    }

    let channel_is_flat = active_pts == default_curve_points().as_slice();
    let any_curve_modified = !s.recipe.curves.is_identity();
    let controls_row = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(ch_row)
        .child(
            row()
                .gap(space::ROW_GAP)
                .items_center()
                .child(
                    text(format!("{} pts", active_pts.len()))
                        .font(ty::mono_compact(k))
                        .color(k.c.text_faint),
                )
                .child(crate::pickers_ui::picker_btn(
                    s,
                    k,
                    crate::pickers_ui::PickTarget::CurvePoint,
                    |s, tx| s.toggle_curve_picker_tx(tx),
                )),
        );

    let body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(controls_row)
        .child(canvas_box)
        .child(crate::tool_presets_ui::curve_presets_block(s, k));

    let reset = mini_reset_btn(k, "Reset active curve channel", channel_is_flat, |s, tx| {
        s.reset_active_curve_channel_tx(tx);
    });

    collapsible_section_card(
        k,
        "sec-tone-curve",
        "Tone Curve",
        s.curve_open,
        any_curve_modified,
        |s| s.toggle_tool_card_open(ToolCardId::ToneCurve),
        s.hovered_info,
        InfoTip {
            title: "5-Tab Tone Curve",
            shortcut: None,
            description: "Fritsch-Carlson monotonic cubic spline across RGB, Luma, and R/G/B channels. Click graph to add a point, drag to shape, double-click to remove.",
            cli_key: "curves.{rgb,luma,red,green,blue}  ·  MCP: darkrune_edit_photo",
            tier: "Tier 1 · Spline",
        },
        Some(reset),
        body,
    )
}

#[derive(Clone, Copy)]
enum WheelSlot {
    Master,
    Shadows,
    Midtones,
    Highlights,
}

impl WheelSlot {
    fn title(self) -> &'static str {
        match self {
            Self::Master => "Master",
            Self::Shadows => "Shadows",
            Self::Midtones => "Midtones",
            Self::Highlights => "Highlights",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Master => "wheel-master",
            Self::Shadows => "wheel-shadows",
            Self::Midtones => "wheel-midtones",
            Self::Highlights => "wheel-highlights",
        }
    }

    fn get(self, r: &DevelopRecipe) -> ColorWheel {
        match self {
            Self::Master => r.master_wheel,
            Self::Shadows => r.shadows_wheel,
            Self::Midtones => r.midtones_wheel,
            Self::Highlights => r.highlights_wheel,
        }
    }

    fn get_mut(self, r: &mut DevelopRecipe) -> &mut ColorWheel {
        match self {
            Self::Master => &mut r.master_wheel,
            Self::Shadows => &mut r.shadows_wheel,
            Self::Midtones => &mut r.midtones_wheel,
            Self::Highlights => &mut r.highlights_wheel,
        }
    }
}

fn color_wheel_disc(k: &Kit, slot: WheelSlot, wheel: ColorWheel, diameter: f32) -> El {
    let puck_pt = wheel_xy_to_point(wheel.hue_x, wheel.hue_y, diameter);
    let center = [diameter * 0.5, diameter * 0.5];
    let arm = size::WHEEL_CROSSHAIR_ARM;
    let modified = !wheel.is_neutral();

    let mut overlay = Shape::new()
        .view_box(diameter, diameter)
        .line(
            [center[0] - arm, center[1]],
            [center[0] + arm, center[1]],
            border::THIN,
            LineCap::Round,
            color::wheel_crosshair(k),
        )
        .line(
            [center[0], center[1] - arm],
            [center[0], center[1] + arm],
            border::THIN,
            LineCap::Round,
            color::wheel_crosshair(k),
        );

    if wheel.hue_x.hypot(wheel.hue_y) > 0.02 {
        overlay = overlay.line(
            center,
            puck_pt,
            border::CURVE_GHOST,
            LineCap::Round,
            color::wheel_tether(k),
        );
    }

    let puck_size = size::WHEEL_PUCK;
    let puck = el()
        .key(format!("{}-puck", slot.key()))
        .absolute(puck_pt[0] - puck_size * 0.5, puck_pt[1] - puck_size * 0.5)
        .size(puck_size, puck_size)
        .radius(radius::circle(puck_size))
        .fill(wheel_puck_color(wheel.hue_x, wheel.hue_y))
        .border(border::ACTIVE, k.c.white)
        .shadow(
            border::PUCK_SHADOW_Y,
            border::PUCK_SHADOW_BLUR,
            color::puck_shadow(k),
        )
        .a11y_hidden();

    el().key(format!("{}-disc", slot.key()))
        .role("slider")
        .label(format!("{} color balance wheel", slot.title()))
        .help(format!("Drag to tint {} hue and chroma", slot.title()))
        .focusable(true)
        .size(diameter, diameter)
        .radius(radius::circle(diameter))
        .pixels(wheel_pixels())
        .border(
            border::REGULAR,
            if modified {
                k.c.border_strong
            } else {
                k.c.border_base
            },
        )
        .shape(overlay)
        .cursor(Cursor::Crosshair)
        .child(puck)
        .on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            let (hx, hy) = pointer_to_wheel_xy(d.x, d.y, d.w.max(1.0));
            let done = matches!(d.phase, Phase::Up);
            if matches!(d.phase, Phase::Move) {
                tx.instant();
            }
            s.update_slider_tx(done, tx, |r| {
                let w = slot.get_mut(r);
                w.hue_x = hx;
                w.hue_y = hy;
            });
        })
}

fn single_color_wheel(s: &AppState, k: &Kit, slot: WheelSlot) -> El {
    let diameter = three_way_wheel_diameter();
    let wheel = slot.get(&s.recipe);
    let modified = !wheel.is_neutral();
    let disc = color_wheel_disc(k, slot, wheel, diameter);

    let theme = tokens::active_theme();
    let title_btn = row()
        .role("button")
        .label(format!("Reset {} wheel", slot.title()))
        .help(format!("Click to reset {} color wheel", slot.title()))
        .focusable(true)
        .items_center()
        .gap(space::XS)
        .child(
            text(slot.title())
                .font(if modified {
                    ty::control_label_medium(k)
                } else {
                    ty::group_label(k)
                })
                .color(if modified { theme.ink } else { theme.ink_muted })
                .truncate_fade(),
        )
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            s.update_slider_tx(true, tx, |r| {
                *slot.get_mut(r) = ColorWheel::default();
            });
        });

    let luma_fmt = format!("Y {:+.2}", wheel.luma);
    let luma_modified = wheel.luma.abs() > 0.005;
    let luma_content =
        row()
            .w_full()
            .h_full()
            .center()
            .child(
                text(&luma_fmt)
                    .font(ty::mono_micro(k))
                    .color(if luma_modified {
                        k.c.text_base
                    } else {
                        k.c.text_muted
                    }),
            );

    let luma_slider = capsule_slider_el(
        k,
        format!("{}-luma", slot.key()),
        format!("{} luminance", slot.title()),
        size::MINI_CAPSULE_SLIDER_H,
        diameter,
        wheel.luma,
        -1.0..=1.0,
        luma_fmt,
        0.0,
        luma_content,
        true,
        move |r, v| {
            slot.get_mut(r).luma = v;
        },
    );

    col()
        .key(slot.key())
        .w(diameter)
        .items_center()
        .gap(space::SM)
        .child(title_btn)
        .child(disc)
        .child(luma_slider)
}

/// Full-size interactive Master Color Balance wheel + global Lightness capsule.
fn master_color_wheel_view(s: &AppState, k: &Kit) -> El {
    large_color_wheel_view(s, k, WheelSlot::Master)
}

/// Enlarged single-wheel view (Capture One Color Balance `Master` / `Shadow` / `Midtone` /
/// `Highlight` tabs): one large disc, hue/sat telemetry and a full-width Lightness slider.
fn large_color_wheel_view(s: &AppState, k: &Kit, slot: WheelSlot) -> El {
    let wheel = slot.get(&s.recipe);
    let diameter = size::MASTER_WHEEL_DIAMETER.min((active_card_inner_w() - 16.0).max(110.0));
    let disc = color_wheel_disc(k, slot, wheel, diameter);
    let mag = wheel.hue_x.hypot(wheel.hue_y).clamp(0.0, 1.0);
    let telemetry = if mag > 0.01 {
        let deg = wheel
            .hue_y
            .atan2(wheel.hue_x)
            .rem_euclid(std::f32::consts::TAU)
            .to_degrees();
        format!("Hue {deg:.0}°  ·  Sat {:.0}%", mag * 100.0)
    } else {
        "Neutral  ·  Drag wheel to tint".to_owned()
    };

    let (luma_key, view_key, set_luma): (&'static str, &'static str, fn(&mut DevelopRecipe, f32)) =
        match slot {
            WheelSlot::Master => ("wheel-master-luma", "color-balance-master", |r, v| {
                r.master_wheel.luma = v
            }),
            WheelSlot::Shadows => ("wheel-shadows-luma-lg", "color-balance-shadows", |r, v| {
                r.shadows_wheel.luma = v
            }),
            WheelSlot::Midtones => (
                "wheel-midtones-luma-lg",
                "color-balance-midtones",
                |r, v| r.midtones_wheel.luma = v,
            ),
            WheelSlot::Highlights => (
                "wheel-highlights-luma-lg",
                "color-balance-highlights",
                |r, v| r.highlights_wheel.luma = v,
            ),
        };
    let luma_slider = develop_slider_inner(
        k,
        luma_key,
        "Lightness",
        None,
        wheel.luma,
        -1.0..=1.0,
        format!("Y {:+.2}", wheel.luma),
        0.0,
        true,
        set_luma,
    );

    col()
        .key(view_key)
        .w_full()
        .items_center()
        .gap(space::MD)
        .child(disc)
        .child(
            text(telemetry)
                .font(ty::mono_compact(k))
                .color(if mag > 0.01 {
                    k.c.text_base
                } else {
                    k.c.text_faint
                }),
        )
        .child(luma_slider)
}

/// Capture One-style Color Balance card with `3-Way | Master | Shadow | Mid | High` sliding switcher.
pub(crate) fn color_wheels_section(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let three_way_modified = !s.recipe.shadows_wheel.is_neutral()
        || !s.recipe.midtones_wheel.is_neutral()
        || !s.recipe.highlights_wheel.is_neutral();
    let master_modified = !s.recipe.master_wheel.is_neutral();
    let all_neutral = !three_way_modified && !master_modified;

    let mode_switcher = StudioSegmented::new(
        "cb-mode-switcher",
        s.color_balance_view,
        vec![
            StudioSegment::new(ColorBalanceView::ThreeWay, "3-Way"),
            StudioSegment::new(ColorBalanceView::Master, "Master"),
            StudioSegment::new(ColorBalanceView::Shadows, "Shadow"),
            StudioSegment::new(ColorBalanceView::Midtones, "Mid"),
            StudioSegment::new(ColorBalanceView::Highlights, "High"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Color balance mode")
    .on_select(|s: &mut AppState, view, _tx| {
        s.color_balance_view = view;
    })
    .build(theme);

    let content = match s.color_balance_view {
        ColorBalanceView::ThreeWay => row()
            .w_full()
            .justify_between()
            .items_start()
            .child(single_color_wheel(s, k, WheelSlot::Shadows))
            .child(single_color_wheel(s, k, WheelSlot::Midtones))
            .child(single_color_wheel(s, k, WheelSlot::Highlights)),
        ColorBalanceView::Master => master_color_wheel_view(s, k),
        ColorBalanceView::Shadows => large_color_wheel_view(s, k, WheelSlot::Shadows),
        ColorBalanceView::Midtones => large_color_wheel_view(s, k, WheelSlot::Midtones),
        ColorBalanceView::Highlights => large_color_wheel_view(s, k, WheelSlot::Highlights),
    };

    let body = col()
        .w_full()
        .gap(space::GROUP_GAP)
        .child(mode_switcher)
        .child(content);

    let reset = mini_reset_btn(k, "Reset all color wheels", all_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |r| {
            r.master_wheel = ColorWheel::default();
            r.shadows_wheel = ColorWheel::default();
            r.midtones_wheel = ColorWheel::default();
            r.highlights_wheel = ColorWheel::default();
        });
    });

    collapsible_section_card(
        k,
        "sec-color-wheels",
        "Color Balance",
        s.color_balance_open,
        !all_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::ColorBalance),
        s.hovered_info,
        InfoTip {
            title: "3-Way & Master Color Balance",
            shortcut: None,
            description: "Applies independent hue/chroma tints and luminance offsets across Shadows, Midtones, Highlights, or the Master wheel. Click a wheel title to reset.",
            cli_key: "{shadows,midtones,highlights,master}_wheel  ·  MCP: darkrune_edit_photo",
            tier: "Tier 0 · Color",
        },
        Some(reset),
        body,
    )
}

/// Collapsible 6-Channel Black & White Color Sensitivity Mixer + Capture One Split Tones.
pub(crate) fn bw_section(s: &AppState, k: &Kit) -> El {
    type BwChannelSpec = (
        &'static str,
        &'static str,
        Color,
        f32,
        fn(&mut DevelopRecipe, f32),
    );
    let bw = s.recipe.bw;
    let channels: [BwChannelSpec; 6] = [
        ("sl-bw-red", "Red", color::channel_red(), bw.red, |r, v| {
            r.bw.red = v;
        }),
        (
            "sl-bw-yellow",
            "Yellow",
            color::channel_yellow(),
            bw.yellow,
            |r, v| r.bw.yellow = v,
        ),
        (
            "sl-bw-green",
            "Green",
            color::channel_green(),
            bw.green,
            |r, v| r.bw.green = v,
        ),
        (
            "sl-bw-cyan",
            "Cyan",
            color::channel_cyan(),
            bw.cyan,
            |r, v| r.bw.cyan = v,
        ),
        (
            "sl-bw-blue",
            "Blue",
            color::channel_blue(),
            bw.blue,
            |r, v| r.bw.blue = v,
        ),
        (
            "sl-bw-magenta",
            "Magenta",
            color::channel_magenta(),
            bw.magenta,
            |r, v| r.bw.magenta = v,
        ),
    ];

    let mut body = col().w_full().gap(space::ROW_GAP);
    for (key, label, dot, val, setter) in channels {
        body = body.child(develop_slider_inner(
            k,
            key,
            label,
            Some(dot),
            val,
            -1.0..=1.0,
            format!("{:+.0}", val * 100.0),
            0.0,
            true,
            setter,
        ));
    }

    if bw.enabled {
        let split_mod =
            usize::from(bw.split_shadow_sat > 0.005) + usize::from(bw.split_highlight_sat > 0.005);
        body = body.child(advanced_disclosure_row(
            k,
            "adv-bw-split",
            "Split Tones",
            s.bw_split_open,
            split_mod,
            4,
            |s| s.bw_split_open = !s.bw_split_open,
        ));
        if s.bw_split_open {
            let theme = tokens::active_theme();
            body = body
                .child(
                    SpectralSlider::new(
                        "sl-bw-split-sh-hue",
                        "Shadow Hue",
                        bw.split_shadow_hue,
                        0.0..=360.0,
                        format!("{:.0}°", bw.split_shadow_hue),
                        SpectralSlider::hue_stops(),
                    )
                    .reset_val(0.0)
                    .width(active_card_inner_w())
                    .on_change(|s, v, done, tx| {
                        s.update_slider_tx(done, tx, |r| {
                            r.bw.split_shadow_hue = v.clamp(0.0, 360.0);
                        });
                    })
                    .build(theme),
                )
                .child(develop_slider_inner(
                    k,
                    "sl-bw-split-sh-sat",
                    "Shadow Sat",
                    None,
                    bw.split_shadow_sat,
                    0.0..=1.0,
                    format!("{:.0}", bw.split_shadow_sat * 100.0),
                    0.0,
                    true,
                    |r, v| r.bw.split_shadow_sat = v.clamp(0.0, 1.0),
                ))
                .child(
                    SpectralSlider::new(
                        "sl-bw-split-hi-hue",
                        "Highlight Hue",
                        bw.split_highlight_hue,
                        0.0..=360.0,
                        format!("{:.0}°", bw.split_highlight_hue),
                        SpectralSlider::hue_stops(),
                    )
                    .reset_val(0.0)
                    .width(active_card_inner_w())
                    .on_change(|s, v, done, tx| {
                        s.update_slider_tx(done, tx, |r| {
                            r.bw.split_highlight_hue = v.clamp(0.0, 360.0);
                        });
                    })
                    .build(theme),
                )
                .child(develop_slider_inner(
                    k,
                    "sl-bw-split-hi-sat",
                    "Highlight Sat",
                    None,
                    bw.split_highlight_sat,
                    0.0..=1.0,
                    format!("{:.0}", bw.split_highlight_sat * 100.0),
                    0.0,
                    true,
                    |r, v| r.bw.split_highlight_sat = v.clamp(0.0, 1.0),
                ));
        }
    }

    let theme = tokens::active_theme();
    let enable_sw = StudioSwitch::new("sw-bw-enabled", "Enable Black & White", bw.enabled)
        .compact(true)
        .on_toggle(|s: &mut AppState, tx| {
            let next_on = !s.recipe.bw.enabled;
            if next_on {
                s.bw_open = true;
            }
            s.update_slider_tx(true, tx, |rec| rec.bw.enabled = next_on);
        })
        .build(theme);

    let reset = mini_reset_btn(k, "Reset Black & White", bw.is_neutral(), |s, tx| {
        s.update_slider_tx(true, tx, |rec| rec.bw = BlackAndWhiteParams::default());
    });

    let actions = row()
        .items_center()
        .gap(space::SM)
        .child(enable_sw)
        .child(reset);

    collapsible_section_card(
        k,
        "sec-bw",
        "Black & White",
        s.bw_open,
        !bw.is_neutral(),
        |s| s.toggle_tool_card_open(ToolCardId::BlackAndWhite),
        s.hovered_info,
        InfoTip {
            title: "6-Channel Black & White",
            shortcut: None,
            description: "Simulates panchromatic monochrome emulsion with 6 color filter channels plus optional silver/selenium Split Tones.",
            cli_key: "bw.{enabled,red,yellow,green,cyan,blue,magenta,split_*}",
            tier: "Tier 1 · Monochrome",
        },
        Some(actions),
        body,
    )
}

/// Live swatch color from HSV degrees/sat/value for Advanced Color Slices & Skin Tone.
fn target_swatch_color(hue_deg: f32, sat: f32, val: f32) -> Color {
    let (r, g, b) = hsv_to_rgb(
        hue_deg.rem_euclid(360.0) / 360.0,
        sat.clamp(0.25, 1.0),
        val.clamp(0.32, 0.96),
    );
    tokens::srgb(r, g, b)
}

/// Basic 8-band HSL Color Editor body (tab 1 of Capture One's 3-tab Color Editor).
fn color_editor_basic_body(s: &AppState, k: &Kit) -> El {
    let active_idx = s.selected_hsl_band.min(HSL_BAND_COUNT - 1);
    let band = s.recipe.hsl[active_idx];
    let band_name = HSL_BAND_NAMES[active_idx];

    let mut swatch_row = row()
        .key("hsl-swatches")
        .role("radiogroup")
        .label("Color band")
        .w_full()
        .justify_between()
        .items_center();

    let theme = tokens::active_theme();
    for (i, &band_name) in HSL_BAND_NAMES.iter().enumerate().take(HSL_BAND_COUNT) {
        let selected = i == active_idx;
        let modified = !s.recipe.hsl[i].is_neutral();
        let swatch_col = color::hsl_band_swatch(i);

        let btn = col()
            .key(format!("hsl-swatch-{i}"))
            .role("radio")
            .label(band_name)
            .checked(selected)
            .help(format!("Edit {band_name} hue, saturation and luminance"))
            .focusable(true)
            .items_center()
            .gap(space::TINY)
            .child(
                row()
                    .size(size::SWATCH_RING, size::SWATCH_RING)
                    .center()
                    .radius(radius::circle(size::SWATCH_RING))
                    .fill(if selected {
                        theme.accent_soft
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover(theme.recessed_hover)
                    .border(
                        if selected {
                            border::ACTIVE
                        } else {
                            border::HAIRLINE
                        },
                        if selected {
                            theme.accent.alpha(0.55)
                        } else {
                            Color::TRANSPARENT
                        },
                    )
                    .mark(if selected { MARK_PILL } else { MARK_CONTROL })
                    .child(
                        el().size(size::SWATCH_DOT, size::SWATCH_DOT)
                            .radius(radius::circle(size::SWATCH_DOT))
                            .fill(swatch_col)
                            .border(border::HAIRLINE, color::swatch_rim(k))
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    ),
            )
            .child(
                el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                    .radius(radius::circle(size::MODIFIED_DOT))
                    .fill(if modified {
                        theme.accent
                    } else {
                        Color::TRANSPARENT
                    })
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            )
            .on_press(move |s: &mut AppState| {
                s.selected_hsl_band = i;
            });

        swatch_row = swatch_row.child(btn);
    }

    let band_header = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    el().size(size::BAND_DOT, size::BAND_DOT)
                        .radius(radius::circle(size::BAND_DOT))
                        .fill(color::hsl_band_swatch(active_idx))
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{band_name} Band"))
                        .font(ty::control_label_medium(k))
                        .color(k.c.text_base),
                ),
        )
        .child(mini_reset_btn(
            k,
            "Reset color band",
            band.is_neutral(),
            move |s, tx| {
                s.update_slider_tx(true, tx, |r| {
                    r.hsl[active_idx] = darkrune_core::HslBand::default();
                });
            },
        ));

    let hue_slider = develop_slider_inner(
        k,
        format!("sl-hsl-hue-{active_idx}"),
        "Hue",
        None,
        band.hue,
        -1.0..=1.0,
        format!("{:+.0}°", band.hue * 30.0),
        0.0,
        true,
        move |r, v| r.hsl[active_idx].hue = v,
    );
    let sat_slider = develop_slider_inner(
        k,
        format!("sl-hsl-sat-{active_idx}"),
        "Saturation",
        None,
        band.saturation,
        -1.0..=1.0,
        format!("{:+.0}", band.saturation * 100.0),
        0.0,
        true,
        move |r, v| r.hsl[active_idx].saturation = v,
    );
    let lum_slider = develop_slider_inner(
        k,
        format!("sl-hsl-lum-{active_idx}"),
        "Luminance",
        None,
        band.luminance,
        -1.0..=1.0,
        format!("{:+.0}", band.luminance * 100.0),
        0.0,
        true,
        move |r, v| r.hsl[active_idx].luminance = v,
    );

    col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(swatch_row)
        .child(band_header)
        .child(hue_slider)
        .child(sat_slider)
        .child(lum_slider)
}

/// Advanced Color Editor body (tab 2: 4 custom slices, eyedropper picker, View Range,
/// Uniformity, and Hue/Sat/Lightness adjustments).
fn color_editor_advanced_body(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let idx = s.selected_color_slice.min(ADVANCED_COLOR_SLICE_COUNT - 1);
    let slice = s.recipe.advanced_color[idx].sanitized();
    let viewing_range = s.camera.view_color_range == idx as i32;

    let mut slice_row = row()
        .key("adv-color-slices")
        .role("radiogroup")
        .label("Advanced color slice")
        .w_full()
        .gap(space::XS);
    for i in 0..ADVANCED_COLOR_SLICE_COUNT {
        let sl = s.recipe.advanced_color[i].sanitized();
        let selected = i == idx;
        let dot_col = target_swatch_color(sl.target_hue, sl.target_sat, 0.90);
        let mut pill = apply_calm_pill_border(
            row()
                .key(format!("adv-slice-{i}"))
                .role("radio")
                .label(format!("Color slice {}", i + 1))
                .checked(selected)
                .focusable(true)
                .press_scale(0.97)
                .grow(1.0)
                .min_w(0.0)
                .h(size::PILL_H)
                .center()
                .gap(space::TIGHT)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(if selected {
                    theme.accent_soft
                } else {
                    theme.recessed_bg
                })
                .hover(if selected {
                    theme.accent_soft
                } else {
                    theme.recessed_hover
                })
                .mark(if selected { MARK_PILL } else { MARK_CONTROL })
                .child(
                    el().size(size::CHANNEL_DOT, size::CHANNEL_DOT)
                        .radius(radius::circle(size::CHANNEL_DOT))
                        .fill(dot_col)
                        .border(border::HAIRLINE, color::swatch_rim(k))
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{}", i + 1))
                        .font(if selected {
                            ty::button_compact(k)
                        } else {
                            ty::button_compact_rest(k)
                        })
                        .color(if selected {
                            theme.accent
                        } else {
                            theme.ink_muted
                        }),
                ),
            theme,
            selected,
        );
        if sl.enabled {
            pill = pill.child(
                el().pin(Some(space::XL), None, Some(space::XL), Some(space::MICRO))
                    .h(space::XXS)
                    .radius(space::MICRO)
                    .fill(color::levels_modified_bar())
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }
        slice_row = slice_row.child(pill.on_press(move |s: &mut AppState| {
            s.set_selected_color_slice(i);
        }));
    }

    let swatch_col = target_swatch_color(slice.target_hue, slice.target_sat, 0.90);
    let pick_btn = StudioIconButton::new(&icons::SELECT_ELEMENT, "Pick Color Slice Eyedropper")
        .variant(StudioButtonVariant::Ghost)
        .active(s.color_slice_picker_active)
        .size_pt(size::MINI_AUTO_BTN, size::ICON_SM)
        .help("Click any color on the photo to target this slice")
        .on_press_tx(|s: &mut AppState, tx| s.toggle_color_slice_picker_tx(tx))
        .build(theme);
    let enable_sw = StudioSwitch::new(
        format!("sw-adv-slice-{idx}-enabled"),
        format!("Enable Slice {}", idx + 1),
        slice.enabled,
    )
    .compact(true)
    .on_toggle(move |s: &mut AppState, tx| {
        let next_on = !s.recipe.advanced_color[idx].enabled;
        s.update_slider_tx(true, tx, |r| r.advanced_color[idx].enabled = next_on);
    })
    .build(theme);
    let reset_slice = mini_reset_btn(
        k,
        "Reset active color slice",
        slice.is_neutral(),
        move |s, tx| {
            s.update_slider_tx(true, tx, |r| {
                r.advanced_color[idx] = ColorEditorSlice::default();
            });
        },
    );

    let slice_header = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    el().size(size::TARGET_SWATCH, size::TARGET_SWATCH)
                        .radius(theme.thumb_radius.min(4.0))
                        .continuous_corners()
                        .fill(swatch_col)
                        .border(border::HAIRLINE, color::swatch_rim(k))
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("Slice {} · {:.0}°", idx + 1, slice.target_hue))
                        .font(ty::mono_compact(k))
                        .color(theme.ink),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(space::XS)
                .child(pick_btn)
                .child(enable_sw)
                .child(reset_slice),
        );

    let view_range_row = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            text("View Selected Color Range")
                .font(ty::control_label(k))
                .color(if viewing_range {
                    color::color_range_hud()
                } else {
                    theme.ink_muted
                }),
        )
        .child(
            StudioSwitch::new(
                "sw-adv-view-range",
                "View Selected Color Range",
                viewing_range,
            )
            .compact(true)
            .on_toggle(move |s: &mut AppState, _tx| {
                s.toggle_view_color_range(idx as i32);
            })
            .build(theme),
        );

    let range_mod = usize::from(
        (slice.hue_range - descriptor_default("advanced_color.0.hue_range")).abs() > 0.5,
    ) + usize::from(
        (slice.sat_range - descriptor_default("advanced_color.0.sat_range")).abs() > 0.01,
    ) + usize::from(
        (slice.smoothness - descriptor_default("advanced_color.0.smoothness")).abs() > 0.01,
    ) + usize::from(slice.uniformity.abs() > 0.005);

    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(slice_row)
        .child(slice_header)
        .child(view_range_row)
        .child(develop_slider_inner(
            k,
            format!("sl-adv-{idx}-hue"),
            "Hue",
            None,
            slice.hue_shift,
            descriptor_range("advanced_color.0.hue_shift"),
            format!("{:+.0}°", slice.hue_shift * 60.0),
            descriptor_default("advanced_color.0.hue_shift"),
            true,
            move |r, v| r.advanced_color[idx].hue_shift = v,
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-adv-{idx}-sat"),
            "Saturation",
            None,
            slice.saturation,
            descriptor_range("advanced_color.0.saturation"),
            format!("{:+.0}", slice.saturation * 100.0),
            descriptor_default("advanced_color.0.saturation"),
            true,
            move |r, v| r.advanced_color[idx].saturation = v,
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-adv-{idx}-lum"),
            "Lightness",
            None,
            slice.lightness,
            descriptor_range("advanced_color.0.lightness"),
            format!("{:+.0}", slice.lightness * 100.0),
            descriptor_default("advanced_color.0.lightness"),
            true,
            move |r, v| r.advanced_color[idx].lightness = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-color-range-row",
            "Range & Uniformity",
            s.color_adv_range_open,
            range_mod,
            4,
            |s| s.color_adv_range_open = !s.color_adv_range_open,
        ));

    if s.color_adv_range_open {
        body = body
            .child(develop_slider_inner(
                k,
                format!("sl-adv-{idx}-hue-range"),
                "Hue Range",
                None,
                slice.hue_range,
                descriptor_range("advanced_color.0.hue_range"),
                format!("{:.0}°", slice.hue_range),
                descriptor_default("advanced_color.0.hue_range"),
                true,
                move |r, v| r.advanced_color[idx].hue_range = v,
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-adv-{idx}-sat-range"),
                "Sat Range",
                None,
                slice.sat_range,
                descriptor_range("advanced_color.0.sat_range"),
                format!("{:.0}%", slice.sat_range * 100.0),
                descriptor_default("advanced_color.0.sat_range"),
                true,
                move |r, v| r.advanced_color[idx].sat_range = v,
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-adv-{idx}-smooth"),
                "Smoothness",
                None,
                slice.smoothness,
                descriptor_range("advanced_color.0.smoothness"),
                format!("{:.0}", slice.smoothness * 100.0),
                descriptor_default("advanced_color.0.smoothness"),
                true,
                move |r, v| r.advanced_color[idx].smoothness = v,
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-adv-{idx}-uniformity"),
                "Uniformity",
                None,
                slice.uniformity,
                descriptor_range("advanced_color.0.uniformity"),
                format!("{:.0}", slice.uniformity * 100.0),
                descriptor_default("advanced_color.0.uniformity"),
                true,
                move |r, v| r.advanced_color[idx].uniformity = v,
            ));
    }
    body
}

/// Skin Tone Uniformity body (tab 3 of Capture One's Color Editor).
fn color_editor_skin_tone_body(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let st = s.recipe.skin_tone.sanitized();
    let viewing_range = s.camera.view_color_range == 4;
    let swatch_col = target_swatch_color(st.target_hue, st.target_sat, st.target_lightness);

    let pick_btn = StudioIconButton::new(&icons::SELECT_ELEMENT, "Pick Skin Tone Eyedropper")
        .variant(StudioButtonVariant::Ghost)
        .active(s.skin_picker_active)
        .size_pt(size::MINI_AUTO_BTN, size::ICON_SM)
        .help("Click skin on the photo to sample target hue, saturation and lightness")
        .on_press_tx(|s: &mut AppState, tx| s.toggle_skin_picker_tx(tx))
        .build(theme);
    let enable_sw = StudioSwitch::new(
        "sw-skin-tone-enabled",
        "Enable Skin Tone Uniformity",
        st.enabled,
    )
    .compact(true)
    .on_toggle(|s: &mut AppState, tx| {
        let next_on = !s.recipe.skin_tone.enabled;
        s.update_slider_tx(true, tx, |r| r.skin_tone.enabled = next_on);
    })
    .build(theme);

    let target_header = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    el().size(size::TARGET_SWATCH, size::TARGET_SWATCH)
                        .radius(theme.thumb_radius.min(4.0))
                        .continuous_corners()
                        .fill(swatch_col)
                        .border(border::HAIRLINE, color::swatch_rim(k))
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(format!(
                        "{:.0}° · S{:.0} L{:.0}",
                        st.target_hue,
                        st.target_sat * 100.0,
                        st.target_lightness * 100.0
                    ))
                    .font(ty::mono_compact(k))
                    .color(theme.ink),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(space::XS)
                .child(pick_btn)
                .child(enable_sw),
        );

    let view_range_row = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            text("View Selected Color Range")
                .font(ty::control_label(k))
                .color(if viewing_range {
                    color::color_range_hud()
                } else {
                    theme.ink_muted
                }),
        )
        .child(
            StudioSwitch::new(
                "sw-skin-view-range",
                "View Selected Skin Tone Range",
                viewing_range,
            )
            .compact(true)
            .on_toggle(|s: &mut AppState, _tx| {
                s.toggle_view_color_range(4);
            })
            .build(theme),
        );

    let skin_adv_mod = usize::from(st.amount_hue.abs() > 0.005)
        + usize::from(st.amount_sat.abs() > 0.005)
        + usize::from(st.amount_lightness.abs() > 0.005)
        + usize::from((st.smoothness - descriptor_default("skin_tone.smoothness")).abs() > 0.01);

    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(target_header)
        .child(view_range_row)
        .child(
            text("Uniformity")
                .font(ty::group_label(k))
                .color(theme.ink_faint),
        )
        .child(develop_slider_inner(
            k,
            "sl-skin-uni-hue",
            "Hue",
            None,
            st.uniformity_hue,
            descriptor_range("skin_tone.uniformity_hue"),
            format!("{:.0}", st.uniformity_hue * 100.0),
            descriptor_default("skin_tone.uniformity_hue"),
            true,
            |r, v| r.skin_tone.uniformity_hue = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-skin-uni-sat",
            "Saturation",
            None,
            st.uniformity_sat,
            descriptor_range("skin_tone.uniformity_sat"),
            format!("{:.0}", st.uniformity_sat * 100.0),
            descriptor_default("skin_tone.uniformity_sat"),
            true,
            |r, v| r.skin_tone.uniformity_sat = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-skin-uni-lum",
            "Lightness",
            None,
            st.uniformity_lightness,
            descriptor_range("skin_tone.uniformity_lightness"),
            format!("{:.0}", st.uniformity_lightness * 100.0),
            descriptor_default("skin_tone.uniformity_lightness"),
            true,
            |r, v| r.skin_tone.uniformity_lightness = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-skin-amount-row",
            "Amount & Smoothness",
            s.skin_tone_advanced_open,
            skin_adv_mod,
            4,
            |s| s.skin_tone_advanced_open = !s.skin_tone_advanced_open,
        ));

    if s.skin_tone_advanced_open {
        body = body
            .child(develop_slider_inner(
                k,
                "sl-skin-amt-hue",
                "Hue",
                None,
                st.amount_hue,
                descriptor_range("skin_tone.amount_hue"),
                format!("{:+.0}°", st.amount_hue * 35.0),
                descriptor_default("skin_tone.amount_hue"),
                true,
                |r, v| r.skin_tone.amount_hue = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-skin-amt-sat",
                "Saturation",
                None,
                st.amount_sat,
                descriptor_range("skin_tone.amount_sat"),
                format!("{:+.0}", st.amount_sat * 100.0),
                descriptor_default("skin_tone.amount_sat"),
                true,
                |r, v| r.skin_tone.amount_sat = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-skin-amt-lum",
                "Lightness",
                None,
                st.amount_lightness,
                descriptor_range("skin_tone.amount_lightness"),
                format!("{:+.0}", st.amount_lightness * 100.0),
                descriptor_default("skin_tone.amount_lightness"),
                true,
                |r, v| r.skin_tone.amount_lightness = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-skin-smooth",
                "Smoothness",
                None,
                st.smoothness,
                descriptor_range("skin_tone.smoothness"),
                format!("{:.0}", st.smoothness * 100.0),
                descriptor_default("skin_tone.smoothness"),
                true,
                |r, v| r.skin_tone.smoothness = v,
            ));
    }
    body
}

/// Capture One Pro 3-tab Color Editor (`Basic | Advanced | Skin Tone`).
pub(crate) fn hsl_editor_section(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let basic_modified = s.recipe.hsl.iter().any(|b| !b.is_neutral());
    let adv_modified = s.recipe.advanced_color.iter().any(|sl| !sl.is_neutral());
    let skin_modified = !s.recipe.skin_tone.is_neutral();
    let any_modified = basic_modified || adv_modified || skin_modified;

    let mut mode_row = row()
        .key("color-editor-modes")
        .role("radiogroup")
        .label("Color editor mode")
        .w_full()
        .gap(space::XS);
    for mode in ColorEditorMode::ALL {
        let active = s.color_editor_mode == mode;
        let mode_mod = match mode {
            ColorEditorMode::Basic => basic_modified,
            ColorEditorMode::Advanced => adv_modified,
            ColorEditorMode::SkinTone => skin_modified,
        };
        let mut pill = apply_calm_pill_border(
            row()
                .key(format!("ce-mode-{}", mode.label()))
                .role("radio")
                .label(format!("{} color editor", mode.label()))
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
                .hover(if active {
                    theme.accent_soft
                } else {
                    theme.recessed_hover
                })
                .mark(if active { MARK_PILL } else { MARK_CONTROL })
                .child(
                    text(mode.label())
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
                ),
            theme,
            active,
        );
        if mode_mod {
            pill = pill.child(
                el().pin(Some(space::XL), None, Some(space::XL), Some(space::MICRO))
                    .h(space::XXS)
                    .radius(space::MICRO)
                    .fill(color::levels_modified_bar())
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }
        mode_row = mode_row.child(pill.on_press(move |s: &mut AppState| {
            s.set_color_editor_mode(mode);
        }));
    }

    let mode_body = match s.color_editor_mode {
        ColorEditorMode::Basic => color_editor_basic_body(s, k),
        ColorEditorMode::Advanced => color_editor_advanced_body(s, k),
        ColorEditorMode::SkinTone => color_editor_skin_tone_body(s, k),
    };

    let (reset_label, reset_disabled) = match s.color_editor_mode {
        ColorEditorMode::Basic => ("Reset Basic HSL bands", !basic_modified),
        ColorEditorMode::Advanced => ("Reset all Advanced Color slices", !adv_modified),
        ColorEditorMode::SkinTone => ("Reset Skin Tone Uniformity", !skin_modified),
    };
    let active_mode = s.color_editor_mode;
    let reset_btn = mini_reset_btn(k, reset_label, reset_disabled, move |s, tx| {
        s.update_slider_tx(true, tx, |r| match active_mode {
            ColorEditorMode::Basic => {
                r.hsl = [darkrune_core::HslBand::default(); HSL_BAND_COUNT];
            }
            ColorEditorMode::Advanced => {
                r.advanced_color = [ColorEditorSlice::default(); ADVANCED_COLOR_SLICE_COUNT];
            }
            ColorEditorMode::SkinTone => {
                r.skin_tone = SkinToneParams::default();
            }
        });
    });

    let body = col()
        .w_full()
        .gap(space::CARD_HEADER_GAP)
        .child(mode_row)
        .child(mode_body);

    collapsible_section_card(
        k,
        "sec-hsl",
        "Color Editor",
        s.hsl_open,
        any_modified,
        |s| s.toggle_tool_card_open(ToolCardId::ColorEditor),
        s.hovered_info,
        InfoTip {
            title: "3-Tab Color Editor",
            shortcut: None,
            description: "Targeted 8-band Basic HSL, 4-slice Advanced color targeting with View Range mask, and Capture One Skin Tone Uniformity.",
            cli_key: "hsl.*  ·  advanced_color.*  ·  skin_tone.*",
            tier: "Tier 1 · Selective Color",
        },
        Some(reset_btn),
        body,
    )
}

/// Capture One-style Base Characteristics card exposing Camera Profile (Calibration,
/// Film Simulations, and User `.dcp`/`.icc`/`.cube` profiles), Profile Strength, Film Curve,
/// and Tier 1 `Advanced ▸` (Processing Mode & Profile Strength when neutral).
pub(crate) fn base_characteristics_section(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let active_curve = s.recipe.film_curve;
    let active_mode = s.recipe.processing_mode;
    let active_profile = canonical_profile_id(&s.recipe.camera_profile);
    let profile_strength = s.recipe.profile_strength;
    let profile_is_default = active_profile == DEFAULT_CAMERA_PROFILE;
    let strength_modified = (profile_strength - DEFAULT_PROFILE_STRENGTH).abs() > 0.005;
    let mode_modified = active_mode != ProcessingMode::Photography;
    let is_default = profile_is_default
        && !strength_modified
        && active_curve == FilmCurve::FilmStandard
        && !mode_modified;

    let (active_profile_name, active_profile_matched) = s.active_camera_profile_label();

    let profile_tip = InfoTip {
        title: "Camera Profile",
        shortcut: None,
        description: "Applies a calibrated 33³ linear 3D color LUT (built-in Calibration, Film Simulation, or imported .dcp/.icc/.cube) before tone and color adjustments.",
        cli_key: "camera_profile  ·  profile_strength",
        tier: "Tier 0 · Color Pipeline",
    };

    let mut profile_label_cluster = row()
        .items_center()
        .gap(space::SM)
        .child(text("Camera Profile").font(ty::control_label(k)).color(
            if !profile_is_default || strength_modified {
                theme.ink
            } else {
                theme.ink_muted
            },
        ))
        .child(info_badge(
            k,
            profile_tip,
            s.hovered_info.is_some_and(|h| h.title == profile_tip.title),
        ));

    if active_profile_matched {
        profile_label_cluster = profile_label_cluster.child(
            el().px(space::SM)
                .py(space::MICRO)
                .radius(theme.thumb_radius.min(5.0))
                .continuous_corners()
                .fill(color::mcp_running_bg())
                .border(border::HAIRLINE, color::mcp_running().alpha(0.38))
                .mark(MARK_FLAT)
                .child(
                    text("Matched")
                        .font(ty::badge_label(k))
                        .color(color::mcp_running()),
                ),
        );
    }

    let profile_header_row = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(profile_label_cluster)
        .child(
            text(if strength_modified {
                format!("{:.0}%", profile_strength * 100.0)
            } else if !profile_is_default {
                "100%".to_owned()
            } else {
                "Auto".to_owned()
            })
            .font(ty::mono_compact(k))
            .color(if !profile_is_default || strength_modified {
                theme.accent
            } else {
                theme.ink_faint
            }),
        );

    let picker_chevron = if s.profile_picker_open {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    };

    let mut selector_left = row().items_center().gap(space::SM).min_w(0.0).grow(1.0);
    if !profile_is_default {
        selector_left = selector_left.child(
            el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                .radius(radius::circle(size::MODIFIED_DOT))
                .fill(theme.accent)
                .mark(MARK_FLAT)
                .a11y_hidden(),
        );
    }
    selector_left = selector_left.child(
        text(&active_profile_name)
            .font(if !profile_is_default {
                ty::control_label_medium(k)
            } else {
                ty::control_label(k)
            })
            .color(theme.ink)
            .truncate_fade(),
    );

    let profile_selector_btn = theme
        .apply_recessed_field(
            row()
                .key("camera-profile-selector")
                .role("button")
                .label(format!("Camera Profile: {active_profile_name}"))
                .expanded(s.profile_picker_open)
                .focusable(true)
                .press_scale(0.99)
                .w_full()
                .h(size::CAPSULE_SLIDER_H)
                .px(space::XL)
                .items_center()
                .justify_between()
                .gap(space::SM)
                .hover(theme.recessed_hover)
                .child(selector_left)
                .child(
                    icon(picker_chevron, size::ICON_XS)
                        .color(theme.ink_muted)
                        .a11y_hidden(),
                )
                .on_press(|s: &mut AppState| s.toggle_profile_picker()),
        )
        .mark(MARK_CONTROL);

    let profile_strength_slider = || {
        develop_scalar_slider(
            k,
            "slider-profile-strength",
            "profile_strength",
            "Profile Strength",
            profile_strength,
            format!("{:.0}%", profile_strength * 100.0),
            |r, v| r.profile_strength = v,
        )
    };

    let surface_strength_immediately = s.profile_picker_open || strength_modified;

    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(profile_header_row)
        .child(profile_selector_btn);

    if surface_strength_immediately {
        body = body.child(profile_strength_slider());
    }

    if s.profile_picker_open {
        // Group 1: Calibration (5 built-ins: full-width Auto row + clean 2×2 Studio Airy grid)
        let cal_specs: Vec<_> = BUILTIN_CAMERA_PROFILES
            .iter()
            .filter(|p| p.category == ProfileCategory::Calibration)
            .collect();
        let mut cal_group = col()
            .key("profile-group-calibration")
            .w_full()
            .gap(space::XS)
            .child(
                text("Calibration")
                    .font(ty::group_label(k))
                    .color(theme.ink_faint),
            );
        if let Some(&auto_spec) = cal_specs.first() {
            let active = active_profile == auto_spec.id;
            let pid = auto_spec.id;
            let mut row_left = row().items_center().gap(space::SM).min_w(0.0).grow(1.0);
            if active {
                row_left = row_left.child(
                    el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                        .radius(radius::circle(size::MODIFIED_DOT))
                        .fill(theme.accent)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                );
            }
            row_left = row_left.child(
                text(auto_spec.name)
                    .font(if active {
                        ty::button_compact(k)
                    } else {
                        ty::button_compact_rest(k)
                    })
                    .color(if active {
                        theme.accent
                    } else {
                        theme.ink_muted
                    })
                    .truncate_fade(),
            );
            let mut item = apply_calm_pill_border(
                row()
                    .key(format!("profile-opt-{pid}"))
                    .role("radio")
                    .label(format!("Camera profile {}", auto_spec.name))
                    .checked(active)
                    .focusable(true)
                    .press_scale(0.98)
                    .w_full()
                    .h(size::PILL_COMPACT_H)
                    .px(space::MD)
                    .items_center()
                    .justify_between()
                    .gap(space::SM)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .fill(if active {
                        theme.accent_soft
                    } else {
                        theme.card_bg
                    })
                    .hover(if active {
                        theme.accent_soft
                    } else {
                        theme.recessed_hover
                    })
                    .mark(if active { MARK_PILL } else { MARK_CONTROL })
                    .child(row_left),
                theme,
                active,
            );
            if active {
                item = item.child(text("Active").font(ty::badge_label(k)).color(theme.accent));
            }
            cal_group = cal_group.child(item.on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.set_camera_profile_tx(pid, tx);
            }));
        }
        for chunk in cal_specs.get(1..).unwrap_or(&[]).chunks(2) {
            let mut r = row().w_full().gap(space::PILL_GAP);
            for &spec in chunk {
                let active = active_profile == spec.id;
                let pid = spec.id;
                let mut inner = row()
                    .items_center()
                    .justify_center()
                    .gap(space::XS)
                    .min_w(0.0);
                if active {
                    inner = inner.child(
                        el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                            .radius(radius::circle(size::MODIFIED_DOT))
                            .fill(theme.accent)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    );
                }
                inner = inner.child(
                    text(spec.name)
                        .font(if active {
                            ty::button_compact(k)
                        } else {
                            ty::button_compact_rest(k)
                        })
                        .color(if active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        })
                        .truncate_fade(),
                );
                r = r.child(
                    apply_calm_pill_border(
                        row()
                            .key(format!("profile-opt-{pid}"))
                            .role("radio")
                            .label(format!("Camera profile {}", spec.name))
                            .checked(active)
                            .focusable(true)
                            .press_scale(0.98)
                            .grow(1.0)
                            .min_w(0.0)
                            .h(size::PILL_COMPACT_H)
                            .px(space::SM)
                            .center()
                            .radius(theme.pill_radius)
                            .continuous_corners()
                            .fill(if active {
                                theme.accent_soft
                            } else {
                                theme.card_bg
                            })
                            .hover(if active {
                                theme.accent_soft
                            } else {
                                theme.recessed_hover
                            })
                            .mark(if active { MARK_PILL } else { MARK_CONTROL })
                            .child(inner),
                        theme,
                        active,
                    )
                    .on_press(move |s: &mut AppState, tx: &mut Tx| {
                        s.set_camera_profile_tx(pid, tx);
                    }),
                );
            }
            if chunk.len() == 1 {
                r = r.child(el().grow(1.0).min_w(0.0).a11y_hidden());
            }
            cal_group = cal_group.child(r);
        }

        // Group 2: Film Simulations (9 built-ins in a compact 2-column Studio Airy grid)
        let film_sims: Vec<_> = BUILTIN_CAMERA_PROFILES
            .iter()
            .filter(|p| p.category == ProfileCategory::FilmSimulation)
            .collect();
        let mut sim_group = col()
            .key("profile-group-film-simulations")
            .w_full()
            .gap(space::XS)
            .child(
                text("Film Simulations")
                    .font(ty::group_label(k))
                    .color(theme.ink_faint),
            );
        for chunk in film_sims.chunks(2) {
            let mut r = row().w_full().gap(space::PILL_GAP);
            for &spec in chunk {
                let active = active_profile == spec.id;
                let pid = spec.id;
                let mut inner = row()
                    .items_center()
                    .justify_center()
                    .gap(space::XS)
                    .min_w(0.0);
                if active {
                    inner = inner.child(
                        el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                            .radius(radius::circle(size::MODIFIED_DOT))
                            .fill(theme.accent)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    );
                }
                inner = inner.child(
                    text(spec.name)
                        .font(if active {
                            ty::button_compact(k)
                        } else {
                            ty::button_compact_rest(k)
                        })
                        .color(if active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        })
                        .truncate_fade(),
                );
                r = r.child(
                    apply_calm_pill_border(
                        row()
                            .key(format!("profile-opt-{pid}"))
                            .role("radio")
                            .label(format!("Film simulation {}", spec.name))
                            .checked(active)
                            .focusable(true)
                            .press_scale(0.98)
                            .grow(1.0)
                            .min_w(0.0)
                            .h(size::PILL_COMPACT_H)
                            .px(space::SM)
                            .center()
                            .radius(theme.pill_radius)
                            .continuous_corners()
                            .fill(if active {
                                theme.accent_soft
                            } else {
                                theme.card_bg
                            })
                            .hover(if active {
                                theme.accent_soft
                            } else {
                                theme.recessed_hover
                            })
                            .mark(if active { MARK_PILL } else { MARK_CONTROL })
                            .child(inner),
                        theme,
                        active,
                    )
                    .on_press(move |s: &mut AppState, tx: &mut Tx| {
                        s.set_camera_profile_tx(pid, tx);
                    }),
                );
            }
            if chunk.len() == 1 {
                r = r.child(el().grow(1.0).min_w(0.0).a11y_hidden());
            }
            sim_group = sim_group.child(r);
        }

        // Group 3: User Profiles (.dcp / .icc / .cube) sorted with EXIF camera-matched first
        let mut user_group = col()
            .key("profile-group-user")
            .w_full()
            .gap(space::XS)
            .child(
                text("User Profiles (.dcp / .icc / .cube)")
                    .font(ty::group_label(k))
                    .color(theme.ink_faint),
            );
        if s.user_profiles.is_empty() {
            user_group = user_group.child(
                text("No imported profiles yet")
                    .font(ty::caption(k))
                    .color(theme.ink_faint),
            );
        } else {
            for (desc, matched) in &s.user_profiles {
                let active = active_profile == desc.id;
                let pid = desc.id.clone();
                let mut left_side = row().items_center().gap(space::SM).min_w(0.0).grow(1.0);
                if active {
                    left_side = left_side.child(
                        el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                            .radius(radius::circle(size::MODIFIED_DOT))
                            .fill(theme.accent)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    );
                }
                left_side = left_side.child(
                    text(&desc.name)
                        .font(if active {
                            ty::button_compact(k)
                        } else {
                            ty::button_compact_rest(k)
                        })
                        .color(if active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        })
                        .truncate_fade(),
                );
                let mut item = apply_calm_pill_border(
                    row()
                        .key(format!("profile-opt-{}", desc.id))
                        .role("radio")
                        .label(format!("User camera profile {}", desc.name))
                        .checked(active)
                        .focusable(true)
                        .press_scale(0.98)
                        .w_full()
                        .h(size::PILL_COMPACT_H)
                        .px(space::MD)
                        .items_center()
                        .justify_between()
                        .gap(space::SM)
                        .radius(theme.pill_radius)
                        .continuous_corners()
                        .fill(if active {
                            theme.accent_soft
                        } else {
                            theme.card_bg
                        })
                        .hover(if active {
                            theme.accent_soft
                        } else {
                            theme.recessed_hover
                        })
                        .mark(if active { MARK_PILL } else { MARK_CONTROL })
                        .child(left_side),
                    theme,
                    active,
                );
                if *matched {
                    item = item.child(
                        el().px(space::SM)
                            .py(space::MICRO)
                            .radius(theme.thumb_radius.min(5.0))
                            .continuous_corners()
                            .fill(color::mcp_running_bg())
                            .border(border::HAIRLINE, color::mcp_running().alpha(0.38))
                            .mark(MARK_FLAT)
                            .child(
                                text("Matched")
                                    .font(ty::badge_label(k))
                                    .color(color::mcp_running()),
                            ),
                    );
                }
                user_group =
                    user_group.child(item.on_press(move |s: &mut AppState, tx: &mut Tx| {
                        s.set_camera_profile_tx(&pid, tx);
                    }));
            }
        }

        let import_btn = StudioButton::new("Import Profile (.dcp / .icc / .cube)…")
            .key("import-camera-profile-btn")
            .variant(StudioButtonVariant::Secondary)
            .compact(true)
            .full_width(true)
            .help("Import Camera Profile (.dcp, .icc, .cube)")
            .on_press_tx(|_s: &mut AppState, tx: &mut Tx| {
                crate::menu::trigger_import_profile_dialog(tx);
            })
            .build(theme);
        user_group = user_group.child(import_btn);

        let picker_card = col()
            .key("camera-profile-picker")
            .w_full()
            .padding(space::LG)
            .gap(space::ROW_GAP)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.divider)
            .mark(MARK_FLAT)
            .child(cal_group)
            .child(sim_group)
            .child(user_group);

        body = body.child(picker_card);
    }

    let mut grid = col()
        .key("film-curve-grid")
        .role("radiogroup")
        .label("Base characteristics film curve")
        .w_full()
        .gap(space::PILL_GAP);

    for chunk in FilmCurve::ALL.chunks(2) {
        let mut r = row().w_full().gap(space::PILL_GAP);
        for &curve in chunk {
            let active = active_curve == curve;
            r = r.child(crop_pill_btn(
                k,
                format!("film-curve-{}", curve.cli_slug()),
                "radio",
                format!("Film curve {}", curve.label()),
                curve.label(),
                size::PILL_H,
                active,
                k.c.text_muted,
                move |s, tx| s.set_film_curve_tx(curve, tx),
            ));
        }
        grid = grid.child(r);
    }

    body = body
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    text("Film Curve")
                        .font(ty::control_label(k))
                        .color(k.c.text_muted),
                )
                .child(text(active_curve.label()).font(ty::mono_compact(k)).color(
                    if active_curve == FilmCurve::FilmStandard {
                        k.c.text_faint
                    } else {
                        k.c.text_base
                    },
                )),
        )
        .child(grid);

    // Tier 1 inline `Advanced ▸` disclosure (Profile Strength + Processing Mode)
    let tier1_modified = usize::from(strength_modified) + usize::from(mode_modified);
    body = body.child(advanced_disclosure_row(
        k,
        "base-char-advanced-toggle",
        "Advanced",
        s.base_advanced_open,
        tier1_modified,
        2,
        |s| s.base_advanced_open = !s.base_advanced_open,
    ));

    if s.base_advanced_open || mode_modified {
        let mut mode_row = row()
            .key("processing-mode-row")
            .role("radiogroup")
            .label("Processing mode")
            .w_full()
            .gap(space::PILL_GAP);
        for mode in ProcessingMode::ALL {
            let active = active_mode == mode;
            mode_row = mode_row.child(crop_pill_btn(
                k,
                format!("proc-mode-{}", mode.cli_slug()),
                "radio",
                format!("Processing mode {}", mode.label()),
                mode.label(),
                size::PILL_H,
                active,
                k.c.text_muted,
                move |s, tx| s.set_processing_mode_tx(mode, tx),
            ));
        }

        if s.base_advanced_open && !surface_strength_immediately {
            body = body.child(profile_strength_slider());
        }
        body = body
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        text("Mode")
                            .font(ty::control_label(k))
                            .color(k.c.text_muted),
                    )
                    .child(text(active_mode.label()).font(ty::mono_compact(k)).color(
                        if active_mode == ProcessingMode::FilmNegative {
                            color::film_negative_accent()
                        } else {
                            k.c.text_faint
                        },
                    )),
            )
            .child(mode_row);
    }

    let reset = mini_reset_btn(k, "Reset Base Characteristics", is_default, |s, tx| {
        s.reset_base_characteristics_tx(tx);
    });

    collapsible_section_card(
        k,
        "sec-base-char",
        "Base Characteristics",
        s.base_open,
        !is_default,
        |s| s.toggle_tool_card_open(ToolCardId::BaseCharacteristics),
        s.hovered_info,
        InfoTip {
            title: "Base Characteristics",
            shortcut: None,
            description: "Selects the 33³ Camera Profile LUT (Calibration, Film Simulation, or .dcp/.icc/.cube), Profile Strength, base Film Curve, and Photography vs. C-41 Film Negative mode.",
            cli_key: "camera_profile  ·  profile_strength  ·  processing_mode  ·  film_curve",
            tier: "Tier 0 · Pipeline",
        },
        Some(reset),
        body,
    )
}

/// Phase 5 Capture One Film Negative Conversion card (revealed when `Film Negative` mode is active).
pub(crate) fn film_negative_section(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let fn_params = s.recipe.film_negative.sanitized();
    let is_default = fn_params.is_default();

    let swatch_col = tokens::srgb(
        linear_to_srgb((fn_params.base_r / 2.0).clamp(0.0, 1.0)),
        linear_to_srgb((fn_params.base_g / 2.0).clamp(0.0, 1.0)),
        linear_to_srgb((fn_params.base_b / 2.0).clamp(0.0, 1.0)),
    );

    let base_row = row()
        .w_full()
        .px(space::SM)
        .py(space::XS)
        .items_center()
        .justify_between()
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.divider)
        .mark(MARK_FLAT)
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    el().size(size::TARGET_SWATCH, size::TARGET_SWATCH)
                        .radius(theme.thumb_radius.min(4.0))
                        .continuous_corners()
                        .fill(swatch_col)
                        .border(border::HAIRLINE, theme.swatch_rim)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text("Base Mask")
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                ),
        )
        .child(
            text(format!(
                "R {:.2}  G {:.2}  B {:.2}",
                fn_params.base_r, fn_params.base_g, fn_params.base_b
            ))
            .font(ty::mono_micro(k))
            .color(theme.ink),
        );

    let action_row = row()
        .w_full()
        .gap(space::XS)
        .child(crop_pill_btn(
            k,
            "film-neg-pick-base",
            "button",
            "Pick Film Base from raw film border on canvas",
            if s.film_base_picker_active {
                "Picking Base…"
            } else {
                "Pick Film Base"
            },
            size::PILL_H,
            s.film_base_picker_active,
            k.c.text_base,
            |s, tx| s.toggle_film_base_picker_tx(tx),
        ))
        .child(crop_pill_btn(
            k,
            "film-neg-auto-convert",
            "button",
            "Auto-sample border and convert film negative",
            "Auto Base",
            size::PILL_H,
            false,
            k.c.text_muted,
            |s, tx| s.convert_film_negative_auto_tx(tx),
        ));

    let def_fn = FilmNegativeParams::default();
    let fn_rgb_mod = usize::from((fn_params.base_r - def_fn.base_r).abs() > 0.01)
        + usize::from((fn_params.base_g - def_fn.base_g).abs() > 0.01)
        + usize::from((fn_params.base_b - def_fn.base_b).abs() > 0.01);

    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(base_row)
        .child(action_row)
        .child(develop_slider_inner(
            k,
            "sl-fn-density",
            "Density",
            None,
            fn_params.density,
            descriptor_range("film_negative.density"),
            format!("{:+.2} EV", fn_params.density),
            descriptor_default("film_negative.density"),
            true,
            |rec, v| rec.film_negative.density = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-fn-contrast",
            "Contrast",
            None,
            fn_params.contrast,
            descriptor_range("film_negative.contrast"),
            format!("{:+.0}", fn_params.contrast * 100.0),
            descriptor_default("film_negative.contrast"),
            true,
            |rec, v| rec.film_negative.contrast = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-fn-black-clip",
            "Black Clip",
            None,
            fn_params.black_clip,
            descriptor_range("film_negative.black_clip"),
            format!("{:.0}%", fn_params.black_clip * 100.0),
            descriptor_default("film_negative.black_clip"),
            true,
            |rec, v| rec.film_negative.black_clip = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-fn-white-clip",
            "White Clip",
            None,
            fn_params.white_clip,
            descriptor_range("film_negative.white_clip"),
            format!("{:.0}%", fn_params.white_clip * 100.0),
            descriptor_default("film_negative.white_clip"),
            true,
            |rec, v| rec.film_negative.white_clip = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-film-neg-rgb",
            "Base Mask RGB",
            s.film_neg_advanced_open,
            fn_rgb_mod,
            3,
            |s| s.film_neg_advanced_open = !s.film_neg_advanced_open,
        ));

    if s.film_neg_advanced_open {
        body = body
            .child(develop_slider_inner(
                k,
                "sl-fn-base-r",
                "Base Red",
                Some(color::channel_red()),
                fn_params.base_r,
                descriptor_range("film_negative.base_r"),
                format!("{:.2}", fn_params.base_r),
                descriptor_default("film_negative.base_r"),
                true,
                |rec, v| rec.film_negative.base_r = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-fn-base-g",
                "Base Green",
                Some(color::channel_green()),
                fn_params.base_g,
                descriptor_range("film_negative.base_g"),
                format!("{:.2}", fn_params.base_g),
                descriptor_default("film_negative.base_g"),
                true,
                |rec, v| rec.film_negative.base_g = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-fn-base-b",
                "Base Blue",
                Some(color::channel_blue()),
                fn_params.base_b,
                descriptor_range("film_negative.base_b"),
                format!("{:.2}", fn_params.base_b),
                descriptor_default("film_negative.base_b"),
                true,
                |rec, v| rec.film_negative.base_b = v,
            ));
    }

    let reset = mini_reset_btn(k, "Reset Film Negative", is_default, |s, tx| {
        s.reset_film_negative_tx(tx);
    });

    collapsible_section_card(
        k,
        "sec-film-negative",
        "Film Negative",
        s.film_neg_open,
        !is_default,
        |s| s.toggle_tool_card_open(ToolCardId::FilmNegative),
        s.hovered_info,
        InfoTip {
            title: "C-41 Film Negative Inversion",
            shortcut: None,
            description: "Neutralizes the orange C-41 film base mask in linear space and maps negative transmittance to positive density and contrast.",
            cli_key: "film_negative.{base_r,base_g,base_b,density,contrast,black_clip,white_clip}",
            tier: "Tier 0 · Analog",
        },
        Some(reset),
        body,
    )
}

pub(crate) fn white_balance_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;

    let wb_neutral =
        r.temperature.abs() < 0.005 && r.tint.abs() < 0.005 && r.wb_preset == WbPreset::AsShot;
    let effective_wb_preset = if r.wb_preset == WbPreset::AsShot
        && (r.temperature.abs() > 0.005 || r.tint.abs() > 0.005)
    {
        WbPreset::Custom
    } else {
        r.wb_preset
    };
    let kelvin = temperature_to_kelvin(r.temperature);

    // Compact White Balance Preset picker (inline disclosure keeps WB calm by default).
    let wb_presets_row1 = [
        WbPreset::AsShot,
        WbPreset::Daylight,
        WbPreset::Cloudy,
        WbPreset::Shade,
    ];
    let wb_presets_row2 = [WbPreset::Tungsten, WbPreset::Fluorescent, WbPreset::Flash];
    let build_wb_row = |presets: &[WbPreset]| {
        let mut row_el = row().w_full().gap(space::PILL_GAP);
        for &preset in presets {
            let active = effective_wb_preset == preset;
            row_el = row_el.child(crop_pill_btn(
                k,
                format!("wb-preset-{}", preset.cli_slug()),
                "radio",
                format!("White balance preset {}", preset.label()),
                preset.label(),
                size::PILL_COMPACT_H,
                active,
                k.c.text_muted,
                move |s, tx| s.apply_wb_preset_tx(preset, tx),
            ));
        }
        row_el
    };

    let theme = tokens::active_theme();
    let wb_preset_toggle = theme
        .apply_recessed_field(
            row()
                .key("wb-preset-toggle")
                .role("button")
                .label("Toggle White Balance Illuminant Presets")
                .expanded(s.wb_presets_open)
                .focusable(true)
                .press_scale(0.99)
                .w_full()
                .h(size::PILL_H)
                .px(space::MD)
                .items_center()
                .justify_between()
                .hover(theme.recessed_hover)
                .child(
                    text("Preset")
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            text(effective_wb_preset.label())
                                .font(ty::mono_compact(k))
                                .color(if effective_wb_preset == WbPreset::AsShot {
                                    theme.ink_faint
                                } else {
                                    theme.ink
                                }),
                        )
                        .child(
                            icon(
                                if s.wb_presets_open {
                                    &icons::CHEVRON_DOWN
                                } else {
                                    &icons::CHEVRON_RIGHT
                                },
                                size::ICON_XS,
                            )
                            .color(theme.ink_muted)
                            .a11y_hidden(),
                        ),
                )
                .on_press(|s: &mut AppState| s.wb_presets_open = !s.wb_presets_open),
        )
        .mark(MARK_CONTROL);

    let mut wb_preset_block = col()
        .key("wb-presets")
        .role("radiogroup")
        .label("White balance preset")
        .w_full()
        .gap(space::PILL_GAP)
        .child(wb_preset_toggle);

    if s.wb_presets_open {
        wb_preset_block = wb_preset_block
            .child(build_wb_row(&wb_presets_row1))
            .child(build_wb_row(&wb_presets_row2));
    }

    let wb_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(wb_preset_block)
        .child(
            SpectralSlider::new(
                "sl-temp",
                "Temperature",
                r.temperature,
                scalar_range("temperature"),
                format!("{kelvin} K"),
                SpectralSlider::temperature_stops(),
            )
            .reset_val(scalar_default("temperature"))
            .width(active_card_inner_w())
            .on_change(|s, v, done, tx| {
                s.update_slider_tx(done, tx, |rec| {
                    rec.temperature = v;
                    rec.wb_preset = WbPreset::Custom;
                });
            })
            .build(theme),
        )
        .child(
            SpectralSlider::new(
                "sl-tint",
                "Tint",
                r.tint,
                scalar_range("tint"),
                format!("{:+.0}", r.tint * 100.0),
                SpectralSlider::tint_stops(),
            )
            .reset_val(scalar_default("tint"))
            .width(active_card_inner_w())
            .on_change(|s, v, done, tx| {
                s.update_slider_tx(done, tx, |rec| {
                    rec.tint = v;
                    rec.wb_preset = WbPreset::Custom;
                });
            })
            .build(theme),
        );
    let wb_picker = StudioIconButton::new(&icons::SELECT_ELEMENT, "Pick White Balance Eyedropper")
        .variant(StudioButtonVariant::Ghost)
        .active(s.wb_eyedropper_active)
        .size_pt(size::MINI_AUTO_BTN, size::ICON_SM)
        .help("Click any neutral gray pixel on the photo to neutralize white balance")
        .on_press_tx(|s: &mut AppState, tx| s.toggle_wb_eyedropper_tx(tx))
        .build(theme);
    let wb_actions = row()
        .items_center()
        .gap(space::XS)
        .child(wb_picker)
        .child(mini_auto_btn(
            k,
            "btn-auto-wb",
            "Auto White Balance",
            |s, tx| s.auto_white_balance_tx(tx),
        ))
        .child(mini_reset_btn(
            k,
            "Reset White Balance",
            wb_neutral,
            |s, tx| {
                s.update_slider_tx(true, tx, |rec| {
                    rec.temperature = scalar_default("temperature");
                    rec.tint = scalar_default("tint");
                    rec.wb_preset = WbPreset::AsShot;
                });
            },
        ));

    collapsible_section_card(
        k,
        "sec-wb",
        "White Balance",
        s.wb_open,
        !wb_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::WhiteBalance),
        s.hovered_info,
        InfoTip {
            title: "White Balance",
            shortcut: Some("T / Y"),
            description: "Calibrates color temperature (Kelvin) and green/magenta tint in linear scene-referred space. Use the eyedropper on neutral gray or click A for Auto WB.",
            cli_key: "wb_preset  ·  temperature [-1..1]  ·  tint [-1..1]",
            tier: "Tier 0 · Light",
        },
        Some(wb_actions),
        wb_controls,
    )
}

pub(crate) fn exposure_tone_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let tone_neutral = r.exposure.abs() < 0.005
        && r.contrast.abs() < 0.005
        && r.brightness.abs() < 0.005
        && r.highlights.abs() < 0.005
        && r.highlight_recovery.abs() < 0.005
        && r.shadows.abs() < 0.005
        && r.whites.abs() < 0.005
        && r.blacks.abs() < 0.005;
    let tone_adv_mod = usize::from(r.brightness.abs() > 0.005)
        + usize::from(r.whites.abs() > 0.005)
        + usize::from(r.blacks.abs() > 0.005);

    let mut tone_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-exposure",
            "exposure",
            "Exposure",
            r.exposure,
            format!("{:+.2} EV", r.exposure),
            |rec, v| rec.exposure = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-contrast",
            "contrast",
            "Contrast",
            r.contrast,
            format!("{:+.0}", r.contrast * 100.0),
            |rec, v| rec.contrast = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-highlights",
            "highlights",
            "Highlights",
            r.highlights,
            format!("{:+.0}", r.highlights * 100.0),
            |rec, v| rec.highlights = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-highlight-recovery",
            "highlight_recovery",
            "HL Reconstruct",
            r.highlight_recovery,
            format!("{:.0}", r.highlight_recovery * 100.0),
            |rec, v| rec.highlight_recovery = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-shadows",
            "shadows",
            "Shadows",
            r.shadows,
            format!("{:+.0}", r.shadows * 100.0),
            |rec, v| rec.shadows = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-tone-fine",
            "Fine Range",
            s.tone_advanced_open,
            tone_adv_mod,
            3,
            |s| s.tone_advanced_open = !s.tone_advanced_open,
        ));

    if s.tone_advanced_open {
        tone_controls = tone_controls
            .child(develop_scalar_slider(
                k,
                "sl-brightness",
                "brightness",
                "Brightness",
                r.brightness,
                format!("{:+.0}", r.brightness * 100.0),
                |rec, v| rec.brightness = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-whites",
                "whites",
                "Whites",
                r.whites,
                format!("{:+.0}", r.whites * 100.0),
                |rec, v| rec.whites = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-blacks",
                "blacks",
                "Blacks",
                r.blacks,
                format!("{:+.0}", r.blacks * 100.0),
                |rec, v| rec.blacks = v,
            ));
    }

    let tone_actions = row()
        .items_center()
        .gap(space::XS)
        .child(mini_auto_btn(
            k,
            "btn-auto-tone",
            "Auto Exposure & Tone",
            |s, tx| s.auto_tone_tx(tx),
        ))
        .child(mini_reset_btn(
            k,
            "Reset Exposure & Tone",
            tone_neutral,
            |s, tx| {
                s.update_slider_tx(true, tx, |rec| {
                    rec.exposure = scalar_default("exposure");
                    rec.contrast = scalar_default("contrast");
                    rec.brightness = scalar_default("brightness");
                    rec.highlights = scalar_default("highlights");
                    rec.highlight_recovery = scalar_default("highlight_recovery");
                    rec.shadows = scalar_default("shadows");
                    rec.whites = scalar_default("whites");
                    rec.blacks = scalar_default("blacks");
                });
            },
        ));

    collapsible_section_card(
        k,
        "sec-tone",
        "Exposure & Tone",
        s.tone_open,
        !tone_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::ExposureTone),
        s.hovered_info,
        InfoTip {
            title: "Exposure & Tone",
            shortcut: Some("Q / W / A / S"),
            description: "Scene-referred EV exposure, midtone contrast, and highlight/shadow recovery. Expand Fine Range for Brightness, Whites, and Blacks.",
            cli_key: "exposure  ·  contrast  ·  highlights  ·  shadows  ·  brightness  ·  whites  ·  blacks",
            tier: "Tier 0 · Tone",
        },
        Some(tone_actions),
        tone_controls,
    )
}

pub(crate) fn presence_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let presence_neutral = r.vibrance.abs() < 0.005 && r.saturation.abs() < 0.005;
    let presence_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-vibrance",
            "vibrance",
            "Vibrance",
            r.vibrance,
            format!("{:+.0}", r.vibrance * 100.0),
            |rec, v| rec.vibrance = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-saturation",
            "saturation",
            "Saturation",
            r.saturation,
            format!("{:+.0}", r.saturation * 100.0),
            |rec, v| rec.saturation = v,
        ));
    let presence_reset = mini_reset_btn(
        k,
        "Reset Vibrance & Saturation",
        presence_neutral,
        |s, tx| {
            s.update_slider_tx(true, tx, |rec| {
                rec.vibrance = scalar_default("vibrance");
                rec.saturation = scalar_default("saturation");
            });
        },
    );

    collapsible_section_card(
        k,
        "sec-presence",
        "Presence",
        s.presence_open,
        !presence_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::Presence),
        s.hovered_info,
        InfoTip {
            title: "Presence (Vibrance & Saturation)",
            shortcut: Some("R"),
            description: "Skin-protecting Vibrance boosts muted tones gently, while Saturation scales chroma uniformly across the full gamut.",
            cli_key: "vibrance [-1..1]  ·  saturation [-1..1]",
            tier: "Tier 0 · Color",
        },
        Some(presence_reset),
        presence_controls,
    )
}

pub(crate) fn clarity_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let clarity_neutral = r.clarity_method == ClarityMethod::Natural
        && r.clarity.abs() < 0.005
        && r.structure.abs() < 0.005
        && r.dehaze.abs() < 0.005;

    let mut method_row = row()
        .key("clarity-method-row")
        .role("radiogroup")
        .label("Clarity method")
        .w_full()
        .gap(space::PILL_GAP);
    for method in ClarityMethod::ALL {
        let active = r.clarity_method == method;
        method_row = method_row.child(crop_pill_btn(
            k,
            format!("clarity-method-{}", method.cli_slug()),
            "radio",
            format!("Clarity method {}", method.label()),
            method.label(),
            size::PILL_COMPACT_H,
            active,
            k.c.text_muted,
            move |s, tx| s.set_clarity_method_tx(method, tx),
        ));
    }

    let clarity_method_mod = usize::from(r.clarity_method != ClarityMethod::Natural);
    let mut clarity_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-clarity",
            "clarity",
            "Clarity",
            r.clarity,
            format!("{:+.0}", r.clarity * 100.0),
            |rec, v| rec.clarity = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-structure",
            "structure",
            "Structure",
            r.structure,
            format!("{:+.0}", r.structure * 100.0),
            |rec, v| rec.structure = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-dehaze",
            "dehaze",
            "Dehaze",
            r.dehaze,
            format!("{:+.0}", r.dehaze * 100.0),
            |rec, v| rec.dehaze = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-clarity-method",
            "Clarity Method",
            s.clarity_advanced_open,
            clarity_method_mod,
            1,
            |s| s.clarity_advanced_open = !s.clarity_advanced_open,
        ));
    if s.clarity_advanced_open {
        clarity_controls = clarity_controls.child(method_row);
    }

    let clarity_reset = mini_reset_btn(k, "Reset Clarity & Dehaze", clarity_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |rec| {
            rec.clarity_method = ClarityMethod::Natural;
            rec.clarity = scalar_default("clarity");
            rec.structure = scalar_default("structure");
            rec.dehaze = scalar_default("dehaze");
        });
    });

    collapsible_section_card(
        k,
        "sec-clarity",
        "Clarity & Dehaze",
        s.clarity_open,
        !clarity_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::Clarity),
        s.hovered_info,
        InfoTip {
            title: "Clarity, Structure & Dehaze",
            shortcut: Some("Z"),
            description: "Midtone local contrast (Clarity), fine micro-texture (Structure), and atmospheric contrast recovery (Dehaze) across 4 Capture One algorithms.",
            cli_key: "clarity  ·  structure  ·  dehaze  ·  clarity_method",
            tier: "Tier 0 · Detail",
        },
        Some(
            row()
                .items_center()
                .gap(space::XS)
                .child(mini_auto_btn(
                    k,
                    "btn-auto-dehaze",
                    "Auto Dehaze (dark-channel haze estimate)",
                    |s, tx| {
                        s.run_single_auto_tool_tx(darkrune_core::auto_adjust::AutoTool::Dehaze, tx)
                    },
                ))
                .child(clarity_reset),
        ),
        clarity_controls,
    )
}

pub(crate) fn sharpening_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let def_radius = scalar_default("sharpen_radius");
    let sharpen_neutral = r.sharpen.abs() < 0.005
        && (r.sharpen_radius - def_radius).abs() < 0.01
        && r.sharpen_threshold.abs() < 0.005
        && r.sharpen_halo.abs() < 0.005;
    let sharpen_adv_mod = usize::from((r.sharpen_radius - def_radius).abs() > 0.01)
        + usize::from(r.sharpen_threshold.abs() > 0.005)
        + usize::from(r.sharpen_halo.abs() > 0.005);
    let mut sharpen_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-sharpen",
            "sharpen",
            "Amount",
            r.sharpen,
            format!("{:.0}", r.sharpen * 100.0),
            |rec, v| rec.sharpen = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-sharpen-precision",
            "Precision",
            s.sharpen_advanced_open,
            sharpen_adv_mod,
            3,
            |s| s.sharpen_advanced_open = !s.sharpen_advanced_open,
        ));
    if s.sharpen_advanced_open {
        sharpen_controls = sharpen_controls
            .child(develop_scalar_slider(
                k,
                "sl-sharpen-radius",
                "sharpen_radius",
                "Radius",
                r.sharpen_radius,
                format!("{:.1} px", r.sharpen_radius),
                |rec, v| rec.sharpen_radius = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-sharpen-threshold",
                "sharpen_threshold",
                "Threshold",
                r.sharpen_threshold,
                format!("{:.0}", r.sharpen_threshold * 100.0),
                |rec, v| rec.sharpen_threshold = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-sharpen-halo",
                "sharpen_halo",
                "Halo Suppression",
                r.sharpen_halo,
                format!("{:.0}", r.sharpen_halo * 100.0),
                |rec, v| rec.sharpen_halo = v,
            ));
    }
    let sharpen_reset = mini_reset_btn(k, "Reset Sharpening", sharpen_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |rec| {
            rec.sharpen = scalar_default("sharpen");
            rec.sharpen_radius = scalar_default("sharpen_radius");
            rec.sharpen_threshold = scalar_default("sharpen_threshold");
            rec.sharpen_halo = scalar_default("sharpen_halo");
        });
    });

    collapsible_section_card(
        k,
        "sec-sharpen",
        "Sharpening",
        s.sharpen_open,
        !sharpen_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::Sharpening),
        s.hovered_info,
        InfoTip {
            title: "Unsharp Mask & Halo Suppression",
            shortcut: None,
            description: "Edge-aware sharpening with configurable radius, flat-surface noise threshold, and bright-edge halo suppression.",
            cli_key: "sharpen  ·  sharpen_radius  ·  sharpen_threshold  ·  sharpen_halo",
            tier: "Tier 1 · Detail",
        },
        Some(sharpen_reset),
        sharpen_controls,
    )
}

pub(crate) fn noise_reduction_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let nr_adv_modified = [
        r.nr_details.abs() >= 0.005,
        r.nr_single_pixel.abs() >= 0.005,
        r.moire_amount.abs() >= 0.005,
        (r.moire_pattern - scalar_default("moire_pattern")).abs() >= 0.005,
    ]
    .into_iter()
    .filter(|&m| m)
    .count();
    let nr_neutral =
        r.noise_reduction.abs() < 0.005 && r.nr_color.abs() < 0.005 && nr_adv_modified == 0;
    let mut nr_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-denoise",
            "noise_reduction",
            "Luminance",
            r.noise_reduction,
            format!("{:.0}", r.noise_reduction * 100.0),
            |rec, v| rec.noise_reduction = v,
        ))
        .child(develop_scalar_slider(
            k,
            "sl-nr-color",
            "nr_color",
            "Color",
            r.nr_color,
            format!("{:.0}", r.nr_color * 100.0),
            |rec, v| rec.nr_color = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "disc-nr-advanced",
            "Fine & Moiré",
            s.nr_advanced_open,
            nr_adv_modified,
            4,
            |s| s.nr_advanced_open = !s.nr_advanced_open,
        ));
    if s.nr_advanced_open {
        nr_controls = nr_controls
            .child(develop_scalar_slider(
                k,
                "sl-nr-details",
                "nr_details",
                "Details",
                r.nr_details,
                format!("{:.0}", r.nr_details * 100.0),
                |rec, v| rec.nr_details = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-nr-single-pixel",
                "nr_single_pixel",
                "Single Pixel",
                r.nr_single_pixel,
                format!("{:.0}", r.nr_single_pixel * 100.0),
                |rec, v| rec.nr_single_pixel = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-moire-amount",
                "moire_amount",
                "Moiré",
                r.moire_amount,
                format!("{:.0}", r.moire_amount * 100.0),
                |rec, v| rec.moire_amount = v,
            ))
            .child(develop_scalar_slider(
                k,
                "sl-moire-pattern",
                "moire_pattern",
                "Pattern",
                r.moire_pattern,
                format!("{:.0}", r.moire_pattern * 100.0),
                |rec, v| rec.moire_pattern = v,
            ));
    }
    let nr_reset = mini_reset_btn(k, "Reset Noise Reduction", nr_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |rec| {
            rec.noise_reduction = scalar_default("noise_reduction");
            rec.nr_color = scalar_default("nr_color");
            rec.nr_details = scalar_default("nr_details");
            rec.nr_single_pixel = scalar_default("nr_single_pixel");
            rec.moire_amount = scalar_default("moire_amount");
            rec.moire_pattern = scalar_default("moire_pattern");
        });
    });

    collapsible_section_card(
        k,
        "sec-nr",
        "Noise Reduction",
        s.nr_open,
        !nr_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::NoiseReduction),
        s.hovered_info,
        InfoTip {
            title: "Noise Reduction",
            shortcut: None,
            description: "Separates edge-preserving luminance grain smoothing from chroma color-blotch denoising.",
            cli_key: "noise_reduction · nr_color · nr_details · nr_single_pixel · moire_amount · moire_pattern",
            tier: "Tier 1 · Detail",
        },
        Some(nr_reset),
        nr_controls,
    )
}

pub(crate) fn film_grain_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let def_grain_size = scalar_default("grain_size");
    let grain_neutral = r.grain_type == GrainType::Fine
        && r.grain.abs() < 0.005
        && (r.grain_size - def_grain_size).abs() < 0.005;
    let grain_adv_mod = usize::from(r.grain_type != GrainType::Fine)
        + usize::from((r.grain_size - def_grain_size).abs() > 0.005);
    let mut grain_type_grid = col()
        .key("grain-type-grid")
        .role("radiogroup")
        .label("Film grain type")
        .w_full()
        .gap(space::PILL_GAP);
    for chunk in GrainType::ALL.chunks(3) {
        let mut row_el = row().w_full().gap(space::PILL_GAP);
        for &gt in chunk {
            let active = r.grain_type == gt;
            row_el = row_el.child(crop_pill_btn(
                k,
                format!("grain-type-{}", gt.cli_slug()),
                "radio",
                format!("Film grain type {}", gt.label()),
                gt.label(),
                size::PILL_COMPACT_H,
                active,
                k.c.text_muted,
                move |s, tx| s.set_grain_type_tx(gt, tx),
            ));
        }
        grain_type_grid = grain_type_grid.child(row_el);
    }

    let mut grain_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-grain",
            "grain",
            "Impact",
            r.grain,
            format!("{:.0}", r.grain * 100.0),
            |rec, v| rec.grain = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-grain-structure",
            "Grain Structure",
            s.grain_advanced_open,
            grain_adv_mod,
            7,
            |s| s.grain_advanced_open = !s.grain_advanced_open,
        ));
    if s.grain_advanced_open {
        grain_controls = grain_controls
            .child(grain_type_grid)
            .child(develop_scalar_slider(
                k,
                "sl-grain-size",
                "grain_size",
                "Granularity",
                r.grain_size,
                format!("{:.0}", r.grain_size * 100.0),
                |rec, v| rec.grain_size = v,
            ));
    }
    let grain_reset = mini_reset_btn(k, "Reset Film Grain", grain_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |rec| {
            rec.grain_type = GrainType::Fine;
            rec.grain = scalar_default("grain");
            rec.grain_size = scalar_default("grain_size");
        });
    });

    collapsible_section_card(
        k,
        "sec-grain",
        "Film Grain",
        s.grain_open,
        !grain_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::FilmGrain),
        s.hovered_info,
        InfoTip {
            title: "Silver-Halide Film Grain",
            shortcut: None,
            description: "Organic luminance-weighted grain across 6 analog emulsion profiles (Fine, Silver Rich, Soft, Cubic, Tabular, Harsh).",
            cli_key: "grain  ·  grain_size  ·  grain_type",
            tier: "Tier 1 · Texture",
        },
        Some(grain_reset),
        grain_controls,
    )
}

pub(crate) fn vignetting_card(s: &AppState, k: &Kit) -> El {
    let r = &s.recipe;
    let vignette_neutral =
        r.vignette.abs() < 0.005 && r.vignette_method == VignetteMethod::EllipticOnCrop;
    let vignette_adv_mod = usize::from(r.vignette_method != VignetteMethod::EllipticOnCrop);
    let mut vignette_method_row = row()
        .key("vignette-method-row")
        .role("radiogroup")
        .label("Vignette method")
        .w_full()
        .gap(space::PILL_GAP);
    for method in VignetteMethod::ALL {
        let active = r.vignette_method == method;
        vignette_method_row = vignette_method_row.child(crop_pill_btn(
            k,
            format!("vig-method-{}", method.cli_slug()),
            "radio",
            format!("Vignette method {}", method.label()),
            method.label(),
            size::PILL_COMPACT_H,
            active,
            k.c.text_muted,
            move |s, tx| s.set_vignette_method_tx(method, tx),
        ));
    }
    let mut vignette_controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_scalar_slider(
            k,
            "sl-vignette",
            "vignette",
            "Amount",
            r.vignette,
            format!("{:+.0}", r.vignette * 100.0),
            |rec, v| rec.vignette = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-vignette-method",
            "Vignette Method",
            s.vignette_advanced_open,
            vignette_adv_mod,
            1,
            |s| s.vignette_advanced_open = !s.vignette_advanced_open,
        ));
    if s.vignette_advanced_open {
        vignette_controls = vignette_controls.child(vignette_method_row);
    }
    let vignette_reset = mini_reset_btn(k, "Reset Vignetting", vignette_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |rec| {
            rec.vignette = scalar_default("vignette");
            rec.vignette_method = VignetteMethod::EllipticOnCrop;
        });
    });

    collapsible_section_card(
        k,
        "sec-vignette",
        "Vignetting",
        s.vignette_open,
        !vignette_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::Vignetting),
        s.hovered_info,
        InfoTip {
            title: "Optical Vignetting",
            shortcut: None,
            description: "Subtle natural corner darkening or brightening anchored to the active crop rectangle or full frame.",
            cli_key: "vignette [-1..1]  ·  vignette_method",
            tier: "Tier 1 · Optics",
        },
        Some(vignette_reset),
        vignette_controls,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn crop_pill_btn(
    k: &Kit,
    key: impl Into<String>,
    role: &'static str,
    aria_label: impl Into<String>,
    text_label: &'static str,
    height: f32,
    active: bool,
    rest_text_color: Color,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let theme = tokens::active_theme();
    let mut pill = apply_calm_pill_border(
        row()
            .key(key.into())
            .role(role)
            .label(aria_label.into())
            .focusable(true)
            .press_scale(0.97)
            .grow(1.0)
            .min_w(0.0)
            .h(height)
            .px(space::XS)
            .center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(if active {
                theme.accent_soft
            } else {
                theme.recessed_bg
            })
            .hover(if active {
                theme.accent_soft
            } else {
                theme.recessed_hover
            })
            .mark(if active { MARK_PILL } else { MARK_CONTROL })
            .child(
                text(text_label)
                    .font(if active {
                        ty::button_compact(k)
                    } else {
                        ty::button_compact_rest(k)
                    })
                    .color(if active {
                        theme.accent
                    } else {
                        rest_text_color
                    })
                    .truncate_fade(),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                on_press(s, tx);
            }),
        theme,
        active,
    );
    if role == "radio" {
        pill = pill.checked(active);
    }
    pill
}

pub(crate) fn crop_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let geo = s.recipe.geometry;
    let [disp_w, disp_h] = s.active_display_dims();
    let [out_w, out_h] = geo.cropped_output_size(disp_w, disp_h);

    let build_aspect_row = |presets: &[CropAspect]| {
        let mut r = row().w_full().gap(space::PILL_GAP);
        for &preset in presets {
            let active = geo.aspect_preset == preset;
            r = r.child(crop_pill_btn(
                k,
                format!("aspect-{}", preset.label()),
                "radio",
                format!("Crop aspect {}", preset.label()),
                preset.label(),
                size::ASPECT_PILL_H,
                active,
                theme.ink_muted,
                move |s, tx| s.set_crop_aspect_tx(preset, tx),
            ));
        }
        r
    };
    let primary_aspects = &CropAspect::ALL[..4.min(CropAspect::ALL.len())];
    let more_aspects = &CropAspect::ALL[4.min(CropAspect::ALL.len())..];
    let more_aspect_active = usize::from(more_aspects.contains(&geo.aspect_preset));

    let crop_toggle = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            col()
                .gap(space::MICRO)
                .child(
                    text("Interactive Crop Frame")
                        .font(ty::control_label(k))
                        .color(theme.ink),
                )
                .child(
                    text(format!("Output {out_w}×{out_h} px"))
                        .font(ty::mono_compact(k))
                        .color(theme.ink_muted),
                ),
        )
        .child(
            StudioSwitch::new("sw-crop-mode", "Interactive Crop Frame", s.camera.crop_mode)
                .compact(true)
                .on_toggle(|s: &mut AppState, tx| s.toggle_crop_mode_tx(tx))
                .build(theme),
        );

    let crop_reset = mini_reset_btn(k, "Reset Crop & Geometry", geo.is_identity(), |s, tx| {
        s.update_geometry_slider_tx(true, tx, |rec| rec.geometry.reset());
    });

    let custom_active = geo.aspect_preset == CropAspect::Custom;
    let custom_label = if custom_active {
        format!(
            "Custom {}",
            darkrune_core::format_crop_ratio(geo.sanitized_custom_ratio())
        )
    } else {
        "Custom W:H".to_owned()
    };
    let custom_ratio_row = row()
        .w_full()
        .items_center()
        .gap(space::XS)
        .child(
            el().grow(1.0).min_w(0.0).child(
                studio_text_field_compact(theme, "field-crop-ratio").child(
                    text_input(&s.crop_ratio_edit, ty::control_label(k))
                        .key("input-crop-ratio")
                        .role("textbox")
                        .label("Custom crop aspect ratio")
                        .single_line()
                        .truncate_fade()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .color(theme.ink)
                        .placeholder(custom_label, theme.ink_faint)
                        .caret(theme.ink, theme.accent_ring)
                        .on_edit(|s: &mut AppState| &mut s.crop_ratio_edit)
                        .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx| match ev.key {
                            Key::Enter => {
                                s.apply_custom_crop_ratio_tx(tx);
                                true
                            }
                            Key::Escape => {
                                s.crop_ratio_edit.focused = false;
                                tx.blur();
                                true
                            }
                            _ => false,
                        }),
                ),
            ),
        )
        .child(
            StudioButton::new("Set")
                .key("btn-crop-ratio-set")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .on_press_tx(|s: &mut AppState, tx| s.apply_custom_crop_ratio_tx(tx))
                .build(theme),
        )
        .child(
            StudioButton::new("⇄ Orient")
                .key("btn-crop-orient")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .help("Switch crop orientation (⇧X)")
                .on_press_tx(|s: &mut AppState, tx| s.switch_crop_orientation_tx(tx))
                .build(theme),
        );
    let mut crop_body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(crop_toggle)
        .child(build_aspect_row(primary_aspects))
        .child(custom_ratio_row);
    if !more_aspects.is_empty() {
        crop_body = crop_body.child(advanced_disclosure_row(
            k,
            "adv-crop-ratios",
            "More Ratios",
            s.crop_advanced_open,
            more_aspect_active,
            more_aspects.len(),
            |s| s.crop_advanced_open = !s.crop_advanced_open,
        ));
        if s.crop_advanced_open {
            for chunk in more_aspects.chunks(4) {
                crop_body = crop_body.child(build_aspect_row(chunk));
            }
        }
    }

    let crop_modified = geo.crop != [0.0, 0.0, 1.0, 1.0] || geo.aspect_preset != CropAspect::Free;
    collapsible_section_card(
        k,
        "sec-crop",
        "Crop & Aspect",
        s.crop_open,
        crop_modified,
        |s| s.toggle_tool_card_open(ToolCardId::Crop),
        s.hovered_info,
        InfoTip {
            title: "Crop & Aspect Ratio",
            shortcut: Some("C"),
            description: "Non-destructive crop frame with aspect presets. Drag corners or edges directly on the photo, then press C to apply.",
            cli_key: "geometry.{crop,aspect_preset,custom_ratio,switch_orientation}  ·  ⇧X switch",
            tier: "Tier 0 · Geometry",
        },
        Some(crop_reset),
        crop_body,
    )
}

pub(crate) fn rotate_card(s: &AppState, k: &Kit) -> El {
    let geo = s.recipe.geometry;
    let straighten = develop_slider_inner(
        k,
        "sl-straighten",
        "Straighten",
        None,
        geo.sanitized_straighten_deg(),
        -45.0..=45.0,
        format!("{:+.1}°", geo.sanitized_straighten_deg()),
        0.0,
        false,
        |rec, v| rec.geometry.straighten_deg = v,
    );

    let rot_btn = |key: &'static str,
                   label: &'static str,
                   active: bool,
                   on_press: fn(&mut AppState, &mut Tx)| {
        crop_pill_btn(
            k,
            key,
            "button",
            label,
            label,
            size::ACTION_PILL_H,
            active,
            k.c.text_base,
            on_press,
        )
    };

    let xform_row = row()
        .w_full()
        .gap(space::PILL_GAP)
        .child(rot_btn("btn-rot-ccw", "↺ 90°", false, |s, tx| {
            s.update_geometry_slider_tx(true, tx, |r| {
                r.geometry.rotate_90 = (r.geometry.rotate_90 - 1).rem_euclid(4);
            });
        }))
        .child(rot_btn("btn-rot-cw", "↻ 90°", false, |s, tx| {
            s.update_geometry_slider_tx(true, tx, |r| {
                r.geometry.rotate_90 = (r.geometry.rotate_90 + 1).rem_euclid(4);
            });
        }))
        .child(rot_btn("btn-flip-h", "Flip H", geo.flip_h, |s, tx| {
            s.update_geometry_slider_tx(true, tx, |r| r.geometry.flip_h = !r.geometry.flip_h);
        }))
        .child(rot_btn("btn-flip-v", "Flip V", geo.flip_v, |s, tx| {
            s.update_geometry_slider_tx(true, tx, |r| r.geometry.flip_v = !r.geometry.flip_v);
        }));

    let rot_body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(straighten)
        .child(xform_row);
    let rot_modified = geo.sanitized_straighten_deg().abs() > 0.01
        || geo.rotate_90 != 0
        || geo.flip_h
        || geo.flip_v;

    collapsible_section_card(
        k,
        "sec-rotate",
        "Rotate & Flip",
        s.rotate_open,
        rot_modified,
        |s| s.toggle_tool_card_open(ToolCardId::Rotate),
        s.hovered_info,
        InfoTip {
            title: "Rotate, Straighten & Flip",
            shortcut: None,
            description: "Continuous horizon straighten (-45° to +45°) paired with lossless 90° quarter-turns and horizontal/vertical flips.",
            cli_key: "geometry.{straighten_deg,rotate_90,flip_h,flip_v}",
            tier: "Tier 0 · Geometry",
        },
        Some(mini_auto_btn(
            k,
            "btn-auto-rotate",
            "Auto Rotate (straighten horizon / verticals)",
            |s, tx| s.run_single_auto_tool_tx(darkrune_core::auto_adjust::AutoTool::Rotate, tx),
        )),
        rot_body,
    )
}

pub(crate) fn keystone_card(s: &AppState, k: &Kit) -> El {
    let geo = s.recipe.geometry;
    let ks_neutral = geo.is_keystone_identity();
    let ks_adv_mod = usize::from(geo.keystone_aspect.abs() > 0.005)
        + usize::from(
            (geo.keystone_amount - descriptor_default("geometry.keystone_amount")).abs() > 0.01,
        );
    let mut ks_body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_slider_inner(
            k,
            "sl-ks-vertical",
            "Vertical",
            None,
            geo.keystone_vertical,
            descriptor_range("geometry.keystone_vertical"),
            format!("{:+.0}", geo.keystone_vertical * 100.0),
            descriptor_default("geometry.keystone_vertical"),
            false,
            |r, v| r.geometry.keystone_vertical = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-ks-horizontal",
            "Horizontal",
            None,
            geo.keystone_horizontal,
            descriptor_range("geometry.keystone_horizontal"),
            format!("{:+.0}", geo.keystone_horizontal * 100.0),
            descriptor_default("geometry.keystone_horizontal"),
            false,
            |r, v| r.geometry.keystone_horizontal = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-ks-skew",
            "Skew",
            None,
            geo.keystone_skew,
            descriptor_range("geometry.keystone_skew"),
            format!("{:+.0}", geo.keystone_skew * 100.0),
            descriptor_default("geometry.keystone_skew"),
            false,
            |r, v| r.geometry.keystone_skew = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-keystone-fine",
            "Fine Keystone",
            s.keystone_advanced_open,
            ks_adv_mod,
            2,
            |s| s.keystone_advanced_open = !s.keystone_advanced_open,
        ));
    if s.keystone_advanced_open {
        ks_body = ks_body
            .child(develop_slider_inner(
                k,
                "sl-ks-aspect",
                "Aspect",
                None,
                geo.keystone_aspect,
                descriptor_range("geometry.keystone_aspect"),
                format!("{:+.0}", geo.keystone_aspect * 100.0),
                descriptor_default("geometry.keystone_aspect"),
                false,
                |r, v| r.geometry.keystone_aspect = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-ks-amount",
                "Amount",
                None,
                geo.keystone_amount,
                descriptor_range("geometry.keystone_amount"),
                format!("{:.0}%", geo.keystone_amount * 100.0),
                descriptor_default("geometry.keystone_amount"),
                false,
                |r, v| r.geometry.keystone_amount = v,
            ));
    }
    let ks_reset = mini_reset_btn(k, "Reset Keystone", ks_neutral, |s, tx| {
        s.update_geometry_slider_tx(true, tx, |r| {
            r.geometry.keystone_vertical = descriptor_default("geometry.keystone_vertical");
            r.geometry.keystone_horizontal = descriptor_default("geometry.keystone_horizontal");
            r.geometry.keystone_aspect = descriptor_default("geometry.keystone_aspect");
            r.geometry.keystone_amount = descriptor_default("geometry.keystone_amount");
            r.geometry.keystone_skew = descriptor_default("geometry.keystone_skew");
        });
    });

    collapsible_section_card(
        k,
        "sec-keystone",
        "Keystone",
        s.keystone_open,
        !ks_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::Keystone),
        s.hovered_info,
        InfoTip {
            title: "Keystone Perspective Homography",
            shortcut: None,
            description: "Corrects converging vertical and horizontal architectural lines with aspect compensation and strength blending.",
            cli_key: "geometry.keystone_{vertical,horizontal,skew,aspect,amount}",
            tier: "Tier 1 · Optics",
        },
        Some(
            row()
                .items_center()
                .gap(space::XS)
                .child(mini_auto_btn(
                    k,
                    "btn-auto-keystone",
                    "Auto Keystone (detect converging lines)",
                    |s, tx| {
                        s.run_single_auto_tool_tx(
                            darkrune_core::auto_adjust::AutoTool::Keystone,
                            tx,
                        )
                    },
                ))
                .child(ks_reset),
        ),
        ks_body,
    )
}

pub(crate) fn lens_correction_card(s: &AppState, k: &Kit) -> El {
    let lens = s.recipe.lens.sanitized();
    let lens_neutral = lens.is_identity();
    let lens_adv_mod = usize::from(lens.purple_fringing.abs() > 0.005)
        + usize::from(lens.light_falloff.abs() > 0.005)
        + usize::from(lens.sharpness_falloff.abs() > 0.005)
        + usize::from(lens.diffraction.abs() > 0.005);
    let mut lens_body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_slider_inner(
            k,
            "sl-lens-distortion",
            "Distortion",
            None,
            lens.distortion,
            descriptor_range("lens.distortion"),
            format!("{:+.0}", lens.distortion * 100.0),
            descriptor_default("lens.distortion"),
            false,
            |r, v| r.lens.distortion = v,
        ))
        .child(develop_slider_inner(
            k,
            "sl-lens-ca",
            "Chromatic Aberration",
            None,
            lens.chromatic_aberration,
            descriptor_range("lens.chromatic_aberration"),
            format!("{:+.0}", lens.chromatic_aberration * 100.0),
            descriptor_default("lens.chromatic_aberration"),
            false,
            |r, v| r.lens.chromatic_aberration = v,
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-lens-edge",
            "Edge Cleanup",
            s.lens_advanced_open,
            lens_adv_mod,
            4,
            |s| s.lens_advanced_open = !s.lens_advanced_open,
        ));
    if s.lens_advanced_open {
        lens_body = lens_body
            .child(develop_slider_inner(
                k,
                "sl-lens-fringe",
                "Purple Fringing",
                None,
                lens.purple_fringing,
                descriptor_range("lens.purple_fringing"),
                format!("{:.0}", lens.purple_fringing * 100.0),
                descriptor_default("lens.purple_fringing"),
                true,
                |r, v| r.lens.purple_fringing = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-lens-falloff",
                "Light Falloff",
                None,
                lens.light_falloff,
                descriptor_range("lens.light_falloff"),
                format!("{:.0}", lens.light_falloff * 100.0),
                descriptor_default("lens.light_falloff"),
                true,
                |r, v| r.lens.light_falloff = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-lens-sharp-falloff",
                "Sharpness Falloff",
                None,
                lens.sharpness_falloff,
                descriptor_range("lens.sharpness_falloff"),
                format!("{:.0}", lens.sharpness_falloff * 100.0),
                descriptor_default("lens.sharpness_falloff"),
                true,
                |r, v| r.lens.sharpness_falloff = v,
            ))
            .child(develop_slider_inner(
                k,
                "sl-lens-diffraction",
                "Diffraction",
                None,
                lens.diffraction,
                descriptor_range("lens.diffraction"),
                format!("{:.0}", lens.diffraction * 100.0),
                descriptor_default("lens.diffraction"),
                true,
                |r, v| r.lens.diffraction = v,
            ));
    }
    let theme = tokens::active_theme();
    let hide_distorted_on = lens.hide_distorted;
    lens_body = lens_body.child(
        row()
            .w_full()
            .justify_between()
            .items_center()
            .child(
                text("Hide Distorted Areas")
                    .font(ty::control_label(k))
                    .color(theme.ink),
            )
            .child(
                StudioSwitch::new(
                    "sw-lens-hide-distorted",
                    "Hide Distorted Areas",
                    hide_distorted_on,
                )
                .compact(true)
                .on_toggle(move |s: &mut AppState, tx| {
                    s.update_slider_tx(true, tx, |r| {
                        r.lens.hide_distorted = !hide_distorted_on;
                    });
                })
                .build(theme),
            ),
    );
    let lens_reset = mini_reset_btn(k, "Reset Lens Correction", lens_neutral, |s, tx| {
        s.update_slider_tx(true, tx, |r| {
            r.lens = LensParams::default();
        });
    });

    collapsible_section_card(
        k,
        "sec-lens",
        "Lens Correction",
        s.lens_open,
        !lens_neutral,
        |s| s.toggle_tool_card_open(ToolCardId::LensCorrection),
        s.hovered_info,
        InfoTip {
            title: "Optical Lens Correction",
            shortcut: None,
            description: "Brown-Conrady barrel/pincushion distortion, lateral chromatic aberration, purple fringing, and lens light falloff recovery.",
            cli_key: "lens.{distortion,chromatic_aberration,purple_fringing,light_falloff,sharpness_falloff,diffraction,hide_distorted}",
            tier: "Tier 1 · Optics",
        },
        Some(
            row()
                .items_center()
                .gap(space::XS)
                .child(mini_auto_btn(
                    k,
                    "btn-auto-ca",
                    "Analyze Chromatic Aberration (align red/blue edges to green)",
                    |s, tx| s.run_single_auto_tool_tx(darkrune_core::auto_adjust::AutoTool::Ca, tx),
                ))
                .child(lens_reset),
        ),
        lens_body,
    )
}

pub(crate) fn composition_grid_card(s: &AppState, k: &Kit) -> El {
    let geo = s.recipe.geometry;
    let grid_seg = crate::composition_ui::composition_grid_body(s, k);
    collapsible_section_card(
        k,
        "sec-grid",
        "Composition Grid",
        s.grid_open,
        geo.grid != CompositionGrid::None,
        |s| s.toggle_tool_card_open(ToolCardId::CompositionGrid),
        s.hovered_info,
        InfoTip {
            title: "Composition Grid Overlay",
            shortcut: None,
            description: "Displays Rule of Thirds, Golden Ratio, Diagonal, Golden Spiral, or Golden Triangles guides inside the crop frame; spiral / triangles can be flipped and rotated (also cycled in the titlebar Overlays ▾ popover).",
            cli_key: "geometry.grid",
            tier: "Tier 1 · Guides",
        },
        None,
        grid_seg,
    )
}

pub(crate) fn virtual_variants_card(s: &AppState, k: &Kit) -> El {
    let v_count = s.active_variant_count();
    let v_active = s.active_variant_index();
    let mut variant_pills = row().w_full().gap(space::XS);
    for idx in 0..v_count.min(6) {
        let active = idx == v_active;
        variant_pills = variant_pills.child(crop_pill_btn(
            k,
            format!("style-var-{idx}"),
            "radio",
            format!("Select Variant V{}", idx + 1),
            match idx {
                0 => "V1",
                1 => "V2",
                2 => "V3",
                3 => "V4",
                4 => "V5",
                _ => "V6",
            },
            size::PILL_COMPACT_H,
            active,
            k.c.text_muted,
            move |s, tx| s.select_variant_tx(idx, tx),
        ));
    }
    let variant_actions = row()
        .w_full()
        .gap(space::XS)
        .child(crop_pill_btn(
            k,
            "btn-var-new",
            "button",
            "Create New Neutral Variant",
            "+ New",
            size::PILL_H,
            false,
            k.c.text_base,
            |s, tx| s.new_variant_tx(None, tx),
        ))
        .child(crop_pill_btn(
            k,
            "btn-var-clone",
            "button",
            "Clone Active Variant",
            "Clone",
            size::PILL_H,
            false,
            k.c.text_base,
            |s, tx| s.clone_variant_tx(None, tx),
        ))
        .child(crop_pill_btn(
            k,
            "btn-var-compare",
            "button",
            "Pin or Clear Compare Variant",
            if s.compare_reference.is_some() {
                "Comparing"
            } else {
                "Compare"
            },
            size::PILL_H,
            s.compare_reference.is_some(),
            k.c.text_base,
            |s, tx| s.toggle_compare_variant_tx(tx),
        ));
    collapsible_section_card(
        k,
        "sec-variants",
        "Virtual Variants",
        s.variants_open,
        v_count > 1 || s.compare_reference.is_some(),
        |s| s.toggle_tool_card_open(ToolCardId::VirtualVariants),
        s.hovered_info,
        InfoTip {
            title: "Virtual Variants",
            shortcut: Some("⌘⏎"),
            description: "Stores multiple independent non-destructive looks inside one photo sidecar. Press ⌘⏎ to pin the active variant as a side-by-side Compare Reference.",
            cli_key: "MCP: darkrune_manage_workflow (new/clone/select/compare variant)",
            tier: "Tier 1 · Workflow",
        },
        Some(
            text(format!("V{}/{v_count}", v_active + 1))
                .font(ty::mono_compact(k))
                .color(k.c.text_faint),
        ),
        col()
            .w_full()
            .gap(space::ROW_GAP)
            .child(variant_pills)
            .child(variant_actions),
    )
}

pub(crate) fn builtin_styles_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let mut grid_rows = col().w_full().gap(space::SM);
    for chunk in s.presets.chunks(2) {
        let mut r = row().w_full().gap(space::SM);
        for preset in chunk {
            let active = !s.stack_styles && s.recipe.preset_name.as_deref() == Some(preset.name);
            let id = preset.id;
            let name = preset.name;
            let subtitle = if preset.recipe.bw.enabled || preset.recipe.saturation <= -0.95 {
                "Monochrome"
            } else if preset.recipe.temperature > 0.1 {
                "Warm Analog"
            } else if preset.recipe.clarity > 0.18 {
                "Crisp Studio"
            } else if preset.recipe.is_neutral() {
                "Linear Reset"
            } else {
                "Editorial Color"
            };

            let card = apply_calm_pill_border(
                col()
                    .key(format!("preset-{id}"))
                    .role("button")
                    .label(format!("Apply style {name}"))
                    .focusable(true)
                    .press_scale(0.98)
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(space::XXS)
                    .padding(space::MD)
                    .radius(theme.control_radius)
                    .continuous_corners()
                    .fill(if active {
                        theme.accent_soft
                    } else {
                        theme.recessed_bg
                    })
                    .hover(if active {
                        theme.accent_soft
                    } else {
                        theme.recessed_hover
                    })
                    .mark(if active { MARK_PILL } else { MARK_CONTROL })
                    .child(
                        text(name)
                            .font(ty::control_label_medium(k))
                            .color(if active { theme.accent } else { theme.ink })
                            .truncate_fade(),
                    )
                    .child(
                        text(subtitle)
                            .font(ty::caption(k))
                            .color(theme.ink_faint)
                            .truncate_fade(),
                    )
                    .on_press(move |s: &mut AppState, tx: &mut rune::Tx| s.apply_preset_tx(id, tx)),
                theme,
                active,
            );

            r = r.child(card);
        }
        grid_rows = grid_rows.child(r);
    }

    let styles_body = col().w_full().gap(space::SM).child(grid_rows);
    collapsible_section_card(
        k,
        "sec-styles",
        "Styles & Presets",
        s.styles_open,
        s.recipe.preset_name.is_some(),
        |s| s.toggle_tool_card_open(ToolCardId::BuiltInStyles),
        s.hovered_info,
        InfoTip {
            title: "Built-In Darkroom Styles",
            shortcut: None,
            description: "Non-destructive calibrated film and editorial looks. Enable Stack Styles under User Styles to blend multiple styles additively.",
            cli_key: "dr edit <photo> --preset <id> --mix 0.8",
            tier: "Tier 0 · Styles",
        },
        None,
        styles_body,
    )
}

pub(crate) fn user_styles_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let stack_row = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            text("Stack Styles (Additive Blend)")
                .font(ty::control_label(k))
                .color(if s.stack_styles {
                    theme.ink
                } else {
                    theme.ink_muted
                }),
        )
        .child(
            StudioSwitch::new(
                "sw-stack-styles",
                "Stack Styles cumulatively",
                s.stack_styles,
            )
            .compact(true)
            .on_toggle(|s: &mut AppState, _tx| s.stack_styles = !s.stack_styles)
            .build(theme),
        );

    let strength_val = s.style_strength.clamp(0.0, 1.0);
    let strength_capsule = StudioSlider::new(
        "sl-style-strength",
        "Strength",
        strength_val,
        0.0..=1.0,
        format!("{:.0}%", strength_val * 100.0),
    )
    .reset_val(1.0)
    .width(active_card_inner_w())
    .on_change(|s, v, _done, _tx| {
        s.style_strength = v.clamp(0.0, 1.0);
    })
    .build(theme);

    let save_row = row()
        .w_full()
        .items_center()
        .gap(space::XS)
        .child(
            el().grow(1.0).min_w(0.0).child(
                studio_text_field_compact(theme, "field-style-name").child(
                    text_input(&s.style_name_edit, ty::control_label(k))
                        .key("input-style-name")
                        .role("textbox")
                        .label("User style name")
                        .single_line()
                        .truncate_fade()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .color(theme.ink)
                        .placeholder("Style name…", theme.ink_faint)
                        .caret(theme.ink, theme.accent_ring)
                        .on_edit(|s: &mut AppState| &mut s.style_name_edit)
                        .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx| match ev.key {
                            Key::Enter => {
                                s.save_current_as_user_style_tx(tx);
                                true
                            }
                            Key::Escape => {
                                s.style_name_edit.focused = false;
                                tx.blur();
                                true
                            }
                            _ => false,
                        }),
                ),
            ),
        )
        .child(
            StudioButton::new("Save")
                .key("btn-save-user-style")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .on_press_tx(|s: &mut AppState, tx| s.save_current_as_user_style_tx(tx))
                .build(theme),
        );

    let stack_mod =
        usize::from(s.stack_styles) + usize::from((s.style_strength - 1.0).abs() > 0.01);
    let mut user_styles_body = col().w_full().gap(space::ROW_GAP).child(save_row).child(
        StudioButton::new("Import Capture One Style…")
            .key("btn-import-costyle")
            .variant(StudioButtonVariant::Secondary)
            .compact(true)
            .full_width(true)
            .on_press_tx(|_s: &mut AppState, tx| {
                crate::styles_interop::trigger_import_costyle_dialog(tx)
            })
            .build(theme),
    );
    if s.user_styles.is_empty() {
        user_styles_body = user_styles_body.child(
            text("No saved user styles yet.")
                .font(ty::caption(k))
                .color(theme.ink_faint),
        );
    } else {
        let mut list = col().w_full().gap(space::PILL_GAP);
        for (idx, st) in s.user_styles.iter().enumerate() {
            let item = apply_calm_pill_border(
                row()
                    .key(format!("user-style-{idx}"))
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(space::XS)
                    .px(space::MD)
                    .py(space::SM)
                    .radius(theme.control_radius)
                    .continuous_corners()
                    .fill(theme.recessed_bg)
                    .hover(theme.recessed_hover)
                    .mark(MARK_CONTROL)
                    .child(
                        col()
                            .min_w(0.0)
                            .shrink()
                            .child(
                                text(st.name.as_str())
                                    .font(ty::control_label_medium(k))
                                    .color(theme.ink)
                                    .truncate_fade(),
                            )
                            .child(
                                text(format!("{} group(s)", st.groups.len()))
                                    .font(ty::mono_micro(k))
                                    .color(theme.ink_faint),
                            ),
                    )
                    .child(
                        StudioIconButton::new(&icons::CLOSE, format!("Delete style {}", st.name))
                            .variant(StudioButtonVariant::Ghost)
                            .size_pt(size::MINI_AUTO_BTN, size::ICON_XS)
                            .on_press_tx(move |s: &mut AppState, tx| {
                                s.delete_user_style_tx(idx, tx)
                            })
                            .build(theme),
                    )
                    .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                        s.apply_user_style_tx(idx, tx)
                    }),
                theme,
                false,
            );
            list = list.child(item);
        }
        user_styles_body = user_styles_body.child(list);
    }
    user_styles_body = user_styles_body.child(advanced_disclosure_row(
        k,
        "adv-user-styles-blend",
        "Blending & Stacking",
        s.user_styles_advanced_open,
        stack_mod,
        2,
        |s| s.user_styles_advanced_open = !s.user_styles_advanced_open,
    ));
    if s.user_styles_advanced_open {
        user_styles_body = user_styles_body.child(stack_row).child(strength_capsule);
    }

    collapsible_section_card(
        k,
        "sec-user-styles",
        "User Styles",
        s.user_styles_open,
        !s.user_styles.is_empty(),
        |s| s.toggle_tool_card_open(ToolCardId::UserStyles),
        s.hovered_info,
        InfoTip {
            title: "User Styles & Stacking",
            shortcut: None,
            description: "Save custom grades as reusable user styles in ~/.config/darkrune/styles and stack them with adjustable blend strength.",
            cli_key: "MCP: darkrune_manage_workflow (save/apply/stack user styles)",
            tier: "Tier 1 · Styles",
        },
        Some(
            text(format!("{}", s.user_styles.len()))
                .font(ty::mono_compact(k))
                .color(k.c.text_faint),
        ),
        user_styles_body,
    )
}

pub(crate) fn adjustments_clipboard_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let mut group_grid = col().w_full().gap(space::XS);
    for chunk in ALL_CLIPBOARD_GROUPS.chunks(2) {
        let mut r = row().w_full().gap(space::XS);
        for &(group_id, group_label) in chunk {
            let checked = s.clipboard_groups.contains(group_id);
            let mut check_box = row()
                .size(14.0, 14.0)
                .center()
                .radius(theme.thumb_radius.min(4.0))
                .continuous_corners()
                .fill(if checked {
                    theme.accent
                } else {
                    theme.recessed_bg
                })
                .border(
                    border::HAIRLINE,
                    if checked {
                        theme.accent
                    } else {
                        theme.border_strong
                    },
                )
                .a11y_hidden();
            if checked {
                check_box = check_box.child(
                    icon(&icons::CHECK, 9.0)
                        .color(theme.accent_fg)
                        .a11y_hidden(),
                );
            }
            let cell = apply_calm_pill_border(
                row()
                    .key(format!("clip-grp-{group_id}"))
                    .role("checkbox")
                    .label(group_label)
                    .checked(checked)
                    .focusable(true)
                    .press_scale(0.98)
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .gap(space::SM)
                    .px(space::SM)
                    .py(space::XS)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .fill(if checked {
                        theme.accent_soft
                    } else {
                        theme.recessed_bg
                    })
                    .hover(if checked {
                        theme.accent_soft
                    } else {
                        theme.recessed_hover
                    })
                    .mark(if checked { MARK_PILL } else { MARK_CONTROL })
                    .child(check_box.mark(MARK_FLAT))
                    .child(
                        text(group_label)
                            .font(ty::caption(k))
                            .color(if checked { theme.ink } else { theme.ink_muted })
                            .truncate_fade(),
                    )
                    .on_press(move |s: &mut AppState| s.toggle_clipboard_group(group_id)),
                theme,
                checked,
            );
            r = r.child(cell);
        }
        group_grid = group_grid.child(r);
    }

    let autoselect_btn = StudioButton::new("Autoselect Adjusted")
        .key("btn-clipboard-autoselect")
        .variant(StudioButtonVariant::Ghost)
        .compact(true)
        .full_width(true)
        .on_press(|s: &mut AppState| s.autoselect_adjusted_groups())
        .build(theme);

    let clipboard_actions = row()
        .w_full()
        .gap(space::SM)
        .child(
            StudioButton::new("Copy")
                .key("btn-clipboard-copy")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .icon(&icons::COPY)
                .help("Copy adjustments (⌘⇧C)")
                .on_press_tx(|s: &mut AppState, tx| s.copy_adjustments_tx(tx))
                .build(theme)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            StudioButton::new("Apply Selected")
                .key("btn-clipboard-apply")
                .variant(StudioButtonVariant::PrimaryCta)
                .compact(true)
                .help("Apply selected adjustments (⌘⇧V)")
                .disabled(!s.catalog.has_clipboard() || s.clipboard_groups.is_empty())
                .on_press_tx(|s: &mut AppState, tx| s.paste_selected_adjustments_tx(tx))
                .build(theme)
                .grow(1.0)
                .min_w(0.0),
        );

    let reset_all_row = row().w_full().gap(space::MD).child(
        StudioButton::new("Reset All Adjustments")
            .key("btn-reset-all-adjustments")
            .variant(StudioButtonVariant::Danger)
            .icon(&icons::OUTLINE_RESET)
            .full_width(true)
            .help("Reset all adjustments (⌘R)")
            .disabled(s.recipe.is_neutral())
            .on_press_tx(|s: &mut AppState, tx| s.reset_recipe_tx(tx))
            .build(theme),
    );

    let mut clipboard_body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(clipboard_actions)
        .child(autoselect_btn)
        .child(advanced_disclosure_row(
            k,
            "adv-clipboard-groups",
            "Selective Groups",
            s.clipboard_groups_open,
            s.clipboard_groups.len(),
            ALL_CLIPBOARD_GROUPS.len(),
            |s| s.clipboard_groups_open = !s.clipboard_groups_open,
        ));
    if s.clipboard_groups_open {
        clipboard_body = clipboard_body.child(group_grid);
    }
    clipboard_body = clipboard_body.child(reset_all_row);

    collapsible_section_card(
        k,
        "sec-clipboard",
        "Adjustments Clipboard",
        s.clipboard_open,
        s.catalog.has_clipboard(),
        |s| s.toggle_tool_card_open(ToolCardId::AdjustmentsClipboard),
        s.hovered_info,
        InfoTip {
            title: "Selective Adjustments Clipboard",
            shortcut: Some("⌘⇧C / ⌘⇧V"),
            description: "Copy adjustments from the active photo and paste only selected groups (WB, Tone, Color, Detail, Layers, etc.) onto other shots.",
            cli_key: "MCP: darkrune_manage_workflow (copy/apply clipboard)",
            tier: "Tier 1 · Batch",
        },
        Some(
            text(format!(
                "{}/{}",
                s.clipboard_groups.len(),
                ALL_CLIPBOARD_GROUPS.len()
            ))
            .font(ty::mono_compact(k))
            .color(k.c.text_faint),
        ),
        clipboard_body,
    )
}

fn inspector_tabs_nav(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let label_font = ty::badge_label(k);

    let mut builtin_row = row()
        .role("tablist")
        .label("Inspector tabs")
        .grow(1.0)
        .min_w(0.0)
        .padding(3.0)
        .gap(2.0)
        .items_center()
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.divider)
        .mark(MARK_CONTROL);

    let active_panel = s.resolved_active_panel();
    let inner_r = (theme.control_radius - 3.0).max(3.0);
    for (idx, &label) in InspectorTab::LABELS.iter().enumerate() {
        let tab = InspectorTab::from_index(idx);
        let panel = ActiveInspectorPanel::BuiltIn(tab);
        let is_active = active_panel == panel;
        let mut pill = row()
            .key(format!("inspector-tabs-seg-{idx}"))
            .role("tab")
            .label(label)
            .checked(is_active)
            .cursor(Cursor::Default)
            .focusable(true)
            .press_scale(0.98)
            .grow(1.0)
            .min_w(0.0)
            .h(24.0)
            .px(4.0)
            .center()
            .radius(inner_r)
            .continuous_corners()
            .child(
                text(label)
                    .font(label_font)
                    .color(if is_active {
                        theme.ink
                    } else {
                        theme.ink_muted
                    })
                    .truncate_fade(),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.select_inspector_panel(ActiveInspectorPanel::BuiltIn(tab));
            });
        if is_active {
            pill = theme.apply_elevated_pill(pill, inner_r).mark(MARK_PILL);
        } else {
            pill = pill.hover(theme.recessed_hover.alpha(0.65));
        }
        builtin_row = builtin_row.child(pill);
    }

    let edit_active = s.workspace.edit_mode;
    let edit_btn = row()
        .key("btn-tabs-edit-workspace")
        .role("button")
        .label(if edit_active {
            "Done Editing Workspace"
        } else {
            "Edit Workspace"
        })
        .help(if edit_active {
            "Finish editing workspace (Esc)"
        } else {
            "Customize inspector panels, tool order & toolbar"
        })
        .cursor(Cursor::Default)
        .checked(edit_active)
        .focusable(true)
        .press_scale(0.95)
        .size(28.0, 28.0)
        .center()
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if edit_active {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .hover(if edit_active {
            theme.accent.alpha(0.24)
        } else {
            theme.recessed_hover
        })
        .border(
            border::HAIRLINE,
            if edit_active {
                theme.accent.alpha(0.5)
            } else {
                theme.border
            },
        )
        .mark(MARK_CONTROL)
        .child(
            icon(&ICON_EDIT_PENCIL, size::ICON_MD)
                .color(if edit_active {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .a11y_hidden(),
        )
        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.toggle_workspace_edit_mode_tx(tx));

    let mut wrap = col().key("inspector-tabs").w_full().gap(space::XS).child(
        row()
            .w_full()
            .items_center()
            .gap(space::XS)
            .child(builtin_row)
            .child(edit_btn),
    );

    if !s.workspace.config.custom_panels.is_empty() || s.workspace.edit_mode {
        let mut custom_row = row().w_full().gap(space::XS).flex_wrap();
        for panel in &s.workspace.config.custom_panels {
            let pid = panel.id.clone();
            let is_active = matches!(&active_panel, ActiveInspectorPanel::Custom(id) if id == &pid);
            let chip = row()
                .key(format!("inspector-tabs-custom-{pid}"))
                .role("tab")
                .label(panel.name.clone())
                .checked(is_active)
                .cursor(Cursor::Default)
                .focusable(true)
                .press_scale(0.97)
                .h(24.0)
                .max_w(140.0)
                .px(space::SM)
                .items_center()
                .gap(space::XS)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(if is_active {
                    theme.accent_soft
                } else {
                    theme.recessed_bg
                })
                .hover(theme.recessed_hover)
                .border(
                    border::HAIRLINE,
                    if is_active {
                        theme.accent.alpha(0.45)
                    } else {
                        theme.border
                    },
                )
                .mark(if is_active { MARK_PILL } else { MARK_CONTROL })
                .child(
                    icon(workspace_icon(panel.icon), size::ICON_SM)
                        .color(if is_active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        })
                        .a11y_hidden(),
                )
                .child(
                    text(panel.name.clone())
                        .font(label_font)
                        .color(if is_active { theme.accent } else { theme.ink })
                        .min_w(0.0)
                        .shrink()
                        .truncate_fade(),
                )
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    s.select_inspector_panel(ActiveInspectorPanel::Custom(pid.clone()));
                });
            custom_row = custom_row.child(chip);
        }
        if s.workspace.edit_mode {
            custom_row = custom_row.child(
                row()
                    .key("btn-tabs-new-panel")
                    .role("button")
                    .label("New Custom Panel")
                    .cursor(Cursor::Default)
                    .focusable(true)
                    .press_scale(0.96)
                    .h(24.0)
                    .px(space::SM)
                    .items_center()
                    .gap(space::XS)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .fill(theme.accent_soft)
                    .hover(theme.accent.alpha(0.24))
                    .border(border::HAIRLINE, theme.accent.alpha(0.45))
                    .mark(MARK_CONTROL)
                    .child(
                        icon(&ICON_PLUS, size::ICON_SM)
                            .color(theme.accent)
                            .a11y_hidden(),
                    )
                    .child(text("New Panel").font(label_font).color(theme.accent))
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.open_new_panel_editor_tx(tx)),
            );
        }
        wrap = wrap.child(custom_row);
    }

    wrap
}

/// Complete dual Light/Dark Studio inspector supporting Left (default) or Right docking,
/// BOTH `InspectorNavStyle::Rail` (`VerticalIconRail` on outer edge) and `InspectorNavStyle::Tabs`,
/// built-in + custom tool panels, optional pinned histogram, and Edit Mode card customization.
pub fn right_inspector_with_key(s: &AppState, k: &Kit, controls_key: u64) -> El {
    let theme = tokens::active_theme();
    let side = s.workspace.config.inspector_side;
    let inspector_w = s
        .inspector_w
        .clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W);
    let is_studio = s.is_studio_mode();
    let use_rail = !is_studio && s.appearance.inspector_nav == InspectorNavStyle::Rail;
    let rail_w = if use_rail { VERTICAL_RAIL_W } else { 0.0 };
    let _width_guard = InspectorDeltaGuard::enter(inspector_w, rail_w);

    let pin_look_dna = is_studio
        && !s.workspace.edit_mode
        && s.active_panel_contains(darkrune_core::ToolCardId::LookDna);
    let pin_histogram = !is_studio
        && s.workspace.config.pin_histogram
        && !s.active_panel_contains(darkrune_core::ToolCardId::Histogram);
    let has_pinned_header = pin_look_dna || pin_histogram || (!is_studio && !use_rail);
    let pinned_header = if has_pinned_header {
        let mut hdr = col()
            .key("inspector-pinned")
            .w_full()
            .gap(space::CARD_HEADER_GAP)
            .padding(space::PANEL_PAD)
            .border_sides(
                [border::NONE, border::NONE, border::REGULAR, border::NONE],
                theme.divider,
            );
        if pin_look_dna {
            let pinned_studio = rune::region_with(
                "studio-pinned-header",
                (controls_key, s.camera.exposure_warning),
                || {
                    col()
                        .w_full()
                        .gap(space::CARD_HEADER_GAP)
                        .child(studio_mini_histogram(s, k))
                        .child(crate::studio_panel::look_dna_card(s, k))
                },
            );
            hdr = hdr.child(pinned_studio);
        }
        if pin_histogram {
            hdr = hdr.child(histogram_panel(s, k));
        }
        if !is_studio && !use_rail {
            hdr = hdr.child(inspector_tabs_nav(s, k));
        }
        Some(hdr)
    } else {
        None
    };

    let active_panel = s.resolved_active_panel();
    let controls_region = rune::region_with("inspector-controls", controls_key, || {
        let panel_label = match &active_panel {
            ActiveInspectorPanel::BuiltIn(tab) => {
                format!("{} adjustments", tab.label())
            }
            ActiveInspectorPanel::Custom(id) => s
                .workspace
                .config
                .custom_panels
                .iter()
                .find(|p| p.id == *id)
                .map(|p| format!("{} custom panel", p.name))
                .unwrap_or_else(|| "Custom panel".to_owned()),
        };

        col().w_full().child(
            col()
                .key("inspector-tabpanel")
                .role("tabpanel")
                .label(panel_label)
                .w_full()
                .padding(space::PANEL_PAD)
                .child(crate::workspace_cards::active_panel_body(s, k)),
        )
    });

    let scroll_viewport = crate::scroller::darkroom_vscroll_fade(
        "inspector-scroll",
        k,
        size::SCROLL_FADE,
        controls_region,
    );

    let outer_border = match side {
        InspectorSide::Left => [border::NONE, border::REGULAR, border::NONE, border::NONE],
        InspectorSide::Right => [border::NONE, border::NONE, border::NONE, border::REGULAR],
    };

    if use_rail {
        let mut content_col = col()
            .key("inspector-content-col")
            .grow(1.0)
            .h_full()
            .min_w(0.0)
            .min_h(0.0);
        if let Some(hdr) = pinned_header {
            content_col = content_col.child(hdr);
        }
        content_col = content_col.child(scroll_viewport);

        let r = &s.recipe;
        let light_mod = r.exposure.abs() > 0.005
            || r.contrast.abs() > 0.005
            || r.brightness.abs() > 0.005
            || r.temperature.abs() > 0.005
            || r.tint.abs() > 0.005
            || r.wb_preset != WbPreset::AsShot
            || r.highlights.abs() > 0.005
            || r.highlight_recovery.abs() > 0.005
            || r.shadows.abs() > 0.005
            || r.whites.abs() > 0.005
            || r.blacks.abs() > 0.005
            || canonical_profile_id(&r.camera_profile) != DEFAULT_CAMERA_PROFILE
            || (r.profile_strength - DEFAULT_PROFILE_STRENGTH).abs() > 0.005
            || r.film_curve != FilmCurve::FilmStandard
            || r.processing_mode != ProcessingMode::Photography
            || !r.film_negative.is_default()
            || !r.levels.is_identity()
            || !r.curves.is_identity();
        let color_mod = !r.shadows_wheel.is_neutral()
            || !r.midtones_wheel.is_neutral()
            || !r.highlights_wheel.is_neutral()
            || !r.master_wheel.is_neutral()
            || r.vibrance.abs() > 0.005
            || r.saturation.abs() > 0.005
            || !r.bw.is_neutral()
            || r.hsl.iter().any(|b| !b.is_neutral())
            || r.advanced_color
                .iter()
                .any(|sl| sl.enabled && !sl.is_neutral())
            || (r.skin_tone.enabled && !r.skin_tone.is_neutral());
        let detail_mod = r.clarity.abs() > 0.005
            || r.clarity_method != ClarityMethod::Natural
            || r.structure.abs() > 0.005
            || r.dehaze.abs() > 0.005
            || r.sharpen > 0.005
            || r.noise_reduction > 0.005
            || r.nr_color > 0.005
            || r.nr_details > 0.005
            || r.nr_single_pixel > 0.005
            || r.moire_amount > 0.005
            || r.vignette.abs() > 0.005
            || r.vignette_method != VignetteMethod::EllipticOnCrop
            || r.grain > 0.005
            || r.grain_type != GrainType::Fine;
        let crop_mod = !r.geometry.is_identity() || !r.lens.is_identity();
        let layers_mod = !r.layers.is_empty() || !r.heal_spots.is_empty();
        let style_mod = r.preset_name.is_some();
        let meta_mod = !s.meta_editor.keywords.is_empty()
            || s.meta_editor
                .fields
                .iter()
                .any(|f| !f.text.trim().is_empty());

        let mut rail_items = vec![
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Light),
                "light",
                "Light",
                &ICON_SUN,
            )
            .with_dot(light_mod),
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Color),
                "color",
                "Color",
                &ICON_RAIL_COLOR,
            )
            .with_dot(color_mod),
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Detail),
                "detail",
                "Detail",
                &ICON_RAIL_DETAIL,
            )
            .with_dot(detail_mod),
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Crop),
                "crop",
                "Crop",
                &ICON_RAIL_CROP,
            )
            .with_dot(crop_mod),
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Layers),
                "layers",
                "Layers",
                &ICON_RAIL_LAYERS,
            )
            .with_dot(layers_mod),
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Presets),
                "presets",
                "Style",
                &ICON_RAIL_STYLE,
            )
            .with_dot(style_mod),
            RailItem::new(
                ActiveInspectorPanel::BuiltIn(InspectorTab::Metadata),
                "metadata",
                "Info",
                &icons::INFO,
            )
            .with_dot(meta_mod),
        ];

        for panel in &s.workspace.config.custom_panels {
            let val = ActiveInspectorPanel::Custom(panel.id.clone());
            let slug = val.slug();
            rail_items.push(
                RailItem::new(val, slug, panel.name.clone(), workspace_icon(panel.icon))
                    .with_custom_id(panel.id.clone()),
            );
        }

        let rail = VerticalIconRail::new("inspector-icon-rail", active_panel, rail_items)
            .width(VERTICAL_RAIL_W)
            .dock_side(side)
            .edit_mode(s.workspace.edit_mode, s.workspace.jiggle)
            .on_select(|s: &mut AppState, panel, _tx| {
                s.select_inspector_panel(panel);
            })
            .build(theme);

        let inspector = row()
            .key("develop-inspector")
            .w(inspector_w)
            .h_full()
            .min_h(0.0)
            .fill(theme.canvas_bg)
            .border_sides(outer_border, theme.divider);

        match side {
            InspectorSide::Left => inspector.child(rail).child(content_col),
            InspectorSide::Right => inspector.child(content_col).child(rail),
        }
    } else {
        let mut inspector = col()
            .key("develop-inspector")
            .w(inspector_w)
            .h_full()
            .min_h(0.0)
            .fill(theme.canvas_bg)
            .border_sides(outer_border, theme.divider);
        if let Some(hdr) = pinned_header {
            inspector = inspector.child(hdr);
        }
        inspector.child(scroll_viewport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_way_wheel_diameter_fits_320pt_min_inspector_and_scales_at_540pt() {
        {
            let _g = InspectorDeltaGuard::enter(size::INSPECTOR_MIN_W, 0.0);
            let inner_w = active_card_inner_w();
            let d = three_way_wheel_diameter();
            assert!(
                (76.0..=128.0).contains(&d),
                "expected 3-way wheel diameter in [76, 128], got {d}"
            );
            assert!(
                3.0 * d + 2.0 * space::SM <= inner_w + 1e-3,
                "3 wheels ({d}) + 2 gaps ({}) must fit inside 320pt inner_w ({inner_w})",
                2.0 * space::SM
            );
        }
        {
            let _g = InspectorDeltaGuard::enter(size::INSPECTOR_MIN_W, VERTICAL_RAIL_W);
            let inner_w = active_card_inner_w();
            let d = three_way_wheel_diameter();
            assert!(
                3.0 * d + 2.0 * space::SM <= inner_w + 1e-3,
                "3 wheels ({d}) + 2 gaps must fit inside 320pt inspector with icon rail ({inner_w})"
            );
        }
        {
            let _g = InspectorDeltaGuard::enter(size::INSPECTOR_MAX_W, 0.0);
            let d = three_way_wheel_diameter();
            assert_eq!(d, 128.0, "540pt inspector should cap 3-way wheels at 128pt");
        }
    }
}
