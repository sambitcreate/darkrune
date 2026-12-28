//! Card 3 — `EFFECT LAYERS` (Collapsed Default in Studio Mode).
//!
//! 2-tier progressive disclosure with zero features removed:
//! - Calm header with count pill (`4`, or `10/12` near cap), active dot, and `+ Add ▾`
//! - Compact 1-line layer rows (`[Eye] [Name] [Blend] [Opacity %]`); clicking expands/collapses
//! - Selected layer upfront: Header (eye + name + collapse chevron + `↑`/`↓` + `×`), `Opacity`,
//!   and ONLY the 1–2 primary feel controls for that layer kind
//! - Disclosure 1 — `Blending & Range ▸`: all 17 Blend Modes (Standard + Fill-Sensitive),
//!   Fill % (when Fill-Sensitive), and Tone Range Blend (`Protect Shadows`, `Protect Highlights`,
//!   `Full Range`)
//! - Disclosure 2 — `Advanced ▸`: all remaining expert controls for that layer kind,
//!   per-layer `Reroll Pattern`, and subtle pipeline stage caption (`HDR Linear` / `Display`).

use std::f32::consts::FRAC_PI_2;

use darkrune_core::{
    BUILTIN_TEXTURE_SPECS, BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind,
    CreativeLayerOp, CreativeLayerUpdate, CreativeStage, GradientStop, HalftonePattern,
    LightLeakStyle, MAX_CREATIVE_LAYERS, PROCEDURAL_TEXTURE_SPECS, TextureStackMode,
    find_builtin_texture_spec,
};
use rune::{Cursor, El, Haptic, Spring, Tx, col, el, icon, row, text};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip};
use crate::studio_panel::{
    ICON_REROLL_SEED, layer_row_icon_btn, selected_creative_layer_index, studio_chip,
    tiny_swatch_dot,
};
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    CardSurface, ICON_ARROW_DOWN, ICON_ARROW_UP, ICON_PLUS, StudioBadge, StudioBadgeTone,
    StudioSegment, StudioSegmented, StudioSlider, StudioTheme, collapsible_studio_card,
};
use crate::widgets::{active_card_inner_w, info_badge};

/// Texture `scale` slider range in stops (`log2`), so halving and doubling the pattern take the
/// same travel. Covers the full `0.25×..=8×` recipe range.
const TEXTURE_SCALE_STOPS: std::ops::RangeInclusive<f32> = -2.0..=3.0;

#[derive(Clone, Copy)]
struct AddLayerTemplate {
    slug: &'static str,
    label: &'static str,
    make: fn() -> CreativeLayer,
}

fn default_halation_layer() -> CreativeLayer {
    CreativeLayer::new(
        "halation",
        "Halation",
        CreativeLayerKind::Halation {
            amount: 0.68,
            threshold: 1.05,
            radius: 0.55,
            scatter: 0.55,
            red_shift: 0.75,
            tint: [1.0, 0.28, 0.10],
        },
    )
}

fn default_bloom_layer() -> CreativeLayer {
    CreativeLayer::new(
        "bloom",
        "Pro-Mist Bloom",
        CreativeLayerKind::Bloom {
            amount: 0.45,
            threshold: 1.0,
            radius: 0.55,
            warmth: 0.15,
            contrast_preserve: 0.60,
        },
    )
}

fn default_lens_blur_layer() -> CreativeLayer {
    CreativeLayer::new(
        "lens_blur",
        "Lens Blur",
        CreativeLayerKind::LensBlur {
            amount: 0.40,
            focus_center: [0.5, 0.5],
            focus_radius: 0.35,
            feather: 0.50,
            tilt_deg: 0.0,
            linear_band: false,
        },
    )
}

fn default_prism_layer() -> CreativeLayer {
    CreativeLayer::new(
        "prism",
        "Prism Dispersion",
        CreativeLayerKind::ChromaticDispersion {
            amount: 0.32,
            radial_falloff: 0.55,
            angle_deg: 0.0,
            cyan_red_balance: 0.0,
        },
    )
}

fn default_headroom_layer() -> CreativeLayer {
    CreativeLayer::new(
        "tonal_headroom",
        "Shadow & Highlight Room",
        CreativeLayerKind::TonalHeadroom {
            shadow_lift: 0.22,
            shadow_range_lo: 0.0,
            shadow_range_hi: 71.0 / 255.0,
            highlight_pull: 0.18,
            highlight_range_lo: 61.0 / 255.0,
            highlight_range_hi: 1.0,
        },
    )
}

fn default_base_substrate_layer() -> CreativeLayer {
    CreativeLayer::new(
        "base_substrate",
        "Paper & Grain Base",
        CreativeLayerKind::BaseSubstrate {
            grain_texture_id: "base_organic_grain".to_owned(),
            grain_opacity: 0.42,
            halftone_texture_id: "base_halftone_screen".to_owned(),
            halftone_opacity: 0.10,
            paper_texture_id: "paper_cotton_rag".to_owned(),
            paper_opacity: 0.26,
            scale: 1.0,
            orthogonal_weave: true,
        },
    )
}

fn default_texture_stack_layer() -> CreativeLayer {
    let mut layer = CreativeLayer::new(
        "texture_stack",
        "Paper & Texture",
        CreativeLayerKind::TextureStack {
            texture_id: "paper_cotton_rag".to_owned(),
            secondary_texture_id: Some("grain_fine_35mm".to_owned()),
            mode: TextureStackMode::PaperBurn,
            pass_count: 2,
            scale: 1.0,
            contrast: 0.08,
            randomize_passes: true,
            tint: [1.0, 0.97, 0.92],
            tint_strength: 0.15,
        },
    );
    layer.opacity = 0.50;
    layer.fill_opacity = 0.70;
    layer
}

fn default_analog_grain_layer() -> CreativeLayer {
    CreativeLayer::new(
        "analog_grain",
        "Film Grain",
        CreativeLayerKind::AnalogGrain {
            amount: 0.34,
            size: 0.45,
            roughness: 0.52,
            color_chroma: 0.22,
            shadow_weight: 0.58,
            highlight_rolloff: 0.48,
        },
    )
}

fn default_dust_layer() -> CreativeLayer {
    let mut layer = CreativeLayer::new(
        "dust_scratches",
        "Dust & Scratches",
        CreativeLayerKind::DustAndScratches {
            dust_density: 0.26,
            hair_density: 0.12,
            scratch_density: 0.10,
            brightness: 0.95,
            size: 0.48,
            contrast: 0.55,
        },
    );
    layer.opacity = 0.65;
    layer
}

fn default_light_leak_layer() -> CreativeLayer {
    let mut layer = CreativeLayer::new(
        "light_leak",
        "Light Leak",
        CreativeLayerKind::LightLeak {
            style: LightLeakStyle::CornerGlow,
            amount: 0.55,
            position: [0.08, 0.14],
            angle_deg: 18.0,
            spread: 0.52,
            color_a: [1.0, 0.36, 0.08],
            color_b: [1.0, 0.72, 0.22],
        },
    );
    layer.opacity = 0.72;
    layer
}

fn default_film_lut_layer() -> CreativeLayer {
    CreativeLayer::new(
        "film_lut",
        "Film Color Grade",
        CreativeLayerKind::FilmLut {
            profile_id: "warm_portra".to_owned(),
            strength: 0.85,
            shadow_toe_crush: 0.05,
            matte_white_cap: 0.95,
            dither: 0.004,
        },
    )
}

fn default_gradient_map_layer() -> CreativeLayer {
    let mut layer = CreativeLayer::new(
        "gradient_map",
        "Gradient Map",
        CreativeLayerKind::GradientMap {
            stops: vec![
                GradientStop::new(0.0, [0.06, 0.09, 0.16]),
                GradientStop::new(0.5, [0.46, 0.44, 0.42]),
                GradientStop::new(1.0, [0.97, 0.94, 0.88]),
            ],
            preserve_luma: 0.35,
        },
    );
    layer.opacity = 0.55;
    layer
}

fn default_halftone_layer() -> CreativeLayer {
    let mut layer = CreativeLayer::new(
        "halftone",
        "Halftone Screen",
        CreativeLayerKind::Halftone {
            pattern: HalftonePattern::Dot,
            frequency: 120.0,
            angle_deg: 45.0,
            contrast: 0.55,
            dot_gain: 0.05,
            ink_color: [0.06, 0.06, 0.07],
            paper_color: [0.97, 0.95, 0.90],
            color_mix: 0.45,
        },
    );
    layer.opacity = 0.42;
    layer
}

fn default_border_frame_layer() -> CreativeLayer {
    CreativeLayer::new(
        "border_frame",
        "Border Frame",
        CreativeLayerKind::BorderFrame {
            style: BorderStyle::CleanFrame,
            width: 0.045,
            aspect_inner: 0.0,
            roughness: 0.18,
            corner_radius: 0.0,
            color: [0.96, 0.95, 0.92],
            inner_shadow: 0.16,
        },
    )
}

const LAYER_CATEGORIES: &[(&str, &[AddLayerTemplate])] = &[
    (
        "Optics & Glow",
        &[
            AddLayerTemplate {
                slug: "halation",
                label: "Halation",
                make: default_halation_layer,
            },
            AddLayerTemplate {
                slug: "bloom",
                label: "Bloom",
                make: default_bloom_layer,
            },
            AddLayerTemplate {
                slug: "lens_blur",
                label: "Lens Blur",
                make: default_lens_blur_layer,
            },
            AddLayerTemplate {
                slug: "prism",
                label: "Prism",
                make: default_prism_layer,
            },
        ],
    ),
    (
        "Paper & Grain",
        &[
            AddLayerTemplate {
                slug: "tonal_headroom",
                label: "Shadow & Highlight Room",
                make: default_headroom_layer,
            },
            AddLayerTemplate {
                slug: "base_substrate",
                label: "Paper & Grain Base",
                make: default_base_substrate_layer,
            },
            AddLayerTemplate {
                slug: "texture_stack",
                label: "Paper & Texture",
                make: default_texture_stack_layer,
            },
            AddLayerTemplate {
                slug: "analog_grain",
                label: "Film Grain",
                make: default_analog_grain_layer,
            },
        ],
    ),
    (
        "Artifacts",
        &[
            AddLayerTemplate {
                slug: "dust_scratches",
                label: "Dust & Scratches",
                make: default_dust_layer,
            },
            AddLayerTemplate {
                slug: "light_leak",
                label: "Light Leak",
                make: default_light_leak_layer,
            },
        ],
    ),
    (
        "Color & Print",
        &[
            AddLayerTemplate {
                slug: "film_lut",
                label: "Film Color",
                make: default_film_lut_layer,
            },
            AddLayerTemplate {
                slug: "gradient_map",
                label: "Gradient Map",
                make: default_gradient_map_layer,
            },
            AddLayerTemplate {
                slug: "halftone",
                label: "Halftone",
                make: default_halftone_layer,
            },
        ],
    ),
    (
        "Frames",
        &[AddLayerTemplate {
            slug: "border_frame",
            label: "Border Frame",
            make: default_border_frame_layer,
        }],
    ),
];

fn add_layer_picker_panel(k: &Kit, theme: &StudioTheme) -> El {
    let mut panel = col()
        .key("studio-add-layer-picker")
        .w_full()
        .padding(space::MD)
        .gap(space::SM)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.border)
        .mark(MARK_FLAT);

    for &(cat_name, templates) in LAYER_CATEGORIES {
        let mut pills = row().w_full().gap(space::XS).flex_wrap();
        for tpl in templates {
            let make_fn = tpl.make;
            let lbl = tpl.label;
            pills = pills.child(studio_chip(
                k,
                theme,
                format!("btn-add-creative-{}", tpl.slug),
                format!("+ {lbl}"),
                false,
                move |s: &mut AppState, tx: &mut Tx| {
                    let layer = make_fn();
                    let before_len = s.recipe.creative_layers.len();
                    s.studio.add_layer_picker_open = false;
                    s.apply_creative_layer_ops_tx(
                        &[CreativeLayerOp::Add { layer, index: None }],
                        format!("Added Effect Layer: {lbl}"),
                        tx,
                    );
                    if s.recipe.creative_layers.len() > before_len
                        && let Some(added) = s.recipe.creative_layers.last()
                    {
                        s.studio.selected_creative_layer_id = Some(added.id.clone());
                        s.studio.layer_blend_open = false;
                        s.studio.layer_advanced_open = false;
                        s.studio.blend_mode_picker_layer_id = None;
                        s.studio.texture_picker_open = false;
                        s.bump_inspector_rev();
                    }
                },
            ));
        }
        panel = panel.child(
            col()
                .w_full()
                .gap(space::XS)
                .child(
                    text(cat_name)
                        .font(ty::group_label(k))
                        .color(theme.ink_faint),
                )
                .child(pills),
        );
    }

    panel
}

fn blend_mode_picker_panel(k: &Kit, theme: &StudioTheme, layer_id: &str, active: BlendMode) -> El {
    let mut wrap = col()
        .key(format!("blend-picker-{layer_id}"))
        .w_full()
        .padding(space::SM)
        .gap(space::SM)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.border)
        .mark(MARK_FLAT);

    let standard_modes: Vec<BlendMode> = BlendMode::ALL
        .iter()
        .copied()
        .filter(|m| !m.is_special_eight())
        .collect();
    let fill_sensitive_modes: Vec<BlendMode> = BlendMode::ALL
        .iter()
        .copied()
        .filter(|m| m.is_special_eight())
        .collect();

    let build_group = |title: &'static str, group_help: &'static str, modes: &[BlendMode]| -> El {
        let mut grid = col().w_full().gap(space::XS).child(
            text(title)
                .font(ty::group_label(k))
                .color(theme.ink_faint)
                .help(group_help),
        );
        for chunk in modes.chunks(2) {
            let mut r = row().w_full().gap(space::XS);
            for &mode in chunk {
                let lid = layer_id.to_owned();
                let is_sel = mode == active;
                let label = mode.label().to_owned();
                r = r.child(
                    row()
                        .key(format!("bm-{}-{}", layer_id, mode.cli_slug()))
                        .role("radio")
                        .label(label.clone())
                        .help(if mode.is_special_eight() {
                            "Fill-Sensitive mode: Fill % shapes color intensity differently from Opacity"
                        } else {
                            "Standard compositing blend mode"
                        })
                        .checked(is_sel)
                        .cursor(Cursor::Default)
                        .focusable(true)
                        .press_scale(0.98)
                        .grow(1.0)
                        .min_w(0.0)
                        .h(24.0)
                        .px(space::SM)
                        .items_center()
                        .radius(theme.thumb_radius)
                        .continuous_corners()
                        .fill(if is_sel {
                            theme.accent_soft
                        } else {
                            theme.elevated_bg
                        })
                        .hover(theme.recessed_hover)
                        .border(
                            border::HAIRLINE,
                            if is_sel {
                                theme.accent.alpha(0.45)
                            } else {
                                theme.border
                            },
                        )
                        .mark(if is_sel { MARK_PILL } else { MARK_CONTROL })
                        .child(
                            text(label)
                                .font(if is_sel {
                                    ty::button_compact(k)
                                } else {
                                    ty::button_compact_rest(k)
                                })
                                .color(if is_sel { theme.accent } else { theme.ink })
                                .truncate_fade(),
                        )
                        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                            s.studio.blend_mode_picker_layer_id = None;
                            s.apply_creative_layer_ops_tx(
                                &[CreativeLayerOp::Update {
                                    id: lid.clone(),
                                    update: CreativeLayerUpdate {
                                        blend_mode: Some(mode),
                                        ..CreativeLayerUpdate::default()
                                    },
                                }],
                                format!("Blend Mode: {}", mode.label()),
                                tx,
                            );
                        }),
                );
            }
            if chunk.len() == 1 {
                r = r.child(el().grow(1.0).min_w(0.0).a11y_hidden());
            }
            grid = grid.child(r);
        }
        grid
    };

    wrap = wrap
        .child(build_group(
            "Standard",
            "Standard layer compositing modes",
            &standard_modes,
        ))
        .child(build_group(
            "Fill-Sensitive",
            "Fill % shapes color saturation and contrast separately from Opacity",
            &fill_sensitive_modes,
        ));

    wrap
}

fn short_blend_tag(mode: BlendMode) -> Option<&'static str> {
    match mode {
        BlendMode::Normal => None,
        BlendMode::Screen => Some("Screen"),
        BlendMode::Multiply => Some("Mult"),
        BlendMode::Overlay => Some("Ovl"),
        BlendMode::SoftLight => Some("Soft"),
        BlendMode::HardLight => Some("Hard"),
        BlendMode::ColorBurn => Some("CBurn"),
        BlendMode::LinearBurn => Some("LBurn"),
        BlendMode::ColorDodge => Some("CDodge"),
        BlendMode::LinearDodge => Some("LDodge"),
        BlendMode::VividLight => Some("Vivid"),
        BlendMode::LinearLight => Some("LinLt"),
        BlendMode::HardMix => Some("HMix"),
        BlendMode::Difference => Some("Diff"),
        BlendMode::Exclusion => Some("Excl"),
        BlendMode::Color => Some("Color"),
        BlendMode::Luminosity => Some("Luma"),
    }
}

fn render_layer_row(
    s: &AppState,
    k: &Kit,
    theme: &StudioTheme,
    idx: usize,
    total: usize,
    layer: &CreativeLayer,
    selected: bool,
) -> El {
    let inner_w = active_card_inner_w();
    let row_inner_w = (inner_w - space::MD * 2.0).max(160.0);

    let lid_sel = layer.id.clone();
    let lid_eye = layer.id.clone();

    let stage_dot_col = match layer.stage() {
        CreativeStage::PreTonemapLinear => color::mask_guide_primary(),
        CreativeStage::PostTonemapDisplay => {
            if selected {
                theme.accent
            } else {
                theme.ink_faint
            }
        }
    };

    let eye_chip = row()
        .key(format!("cl-eye-{}", layer.id))
        .role("button")
        .label(if layer.enabled {
            "Hide layer"
        } else {
            "Show layer"
        })
        .help(if layer.enabled {
            "Hide layer"
        } else {
            "Show layer"
        })
        .cursor(Cursor::Default)
        .focusable(true)
        .press_scale(0.94)
        .size(24.0, 24.0)
        .center()
        .radius(theme.thumb_radius)
        .continuous_corners()
        .fill(if selected {
            theme.card_bg
        } else {
            theme.elevated_bg
        })
        .hover(theme.recessed_hover)
        .border(
            border::HAIRLINE,
            if selected {
                theme.accent.alpha(0.32)
            } else {
                theme.divider
            },
        )
        .mark(MARK_PILL)
        .child(
            icon(
                if layer.enabled {
                    &icons::EYE
                } else {
                    &icons::OUTLINE_EYE_SLASH
                },
                size::ICON_SM,
            )
            .color(if layer.enabled {
                if selected { theme.accent } else { theme.ink }
            } else {
                theme.ink_faint.alpha(0.6)
            })
            .a11y_hidden(),
        )
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            s.apply_creative_layer_ops_tx(
                &[CreativeLayerOp::Toggle {
                    id: lid_eye.clone(),
                    enabled: None,
                }],
                "Toggled Effect Layer",
                tx,
            );
        });

    // Airy single-row representation (36pt, reference Scene list cadence) for unselected layers.
    if !selected {
        let mut right_meta = row().items_center().gap(space::SM);
        if let Some(tag) = short_blend_tag(layer.blend_mode) {
            right_meta = right_meta.child(text(tag).font(ty::badge_label(k)).color(
                if layer.blend_mode.is_special_eight() {
                    theme.accent
                } else {
                    theme.ink_faint
                },
            ));
        }
        right_meta = right_meta.child(
            text(format!("{:.0}%", layer.opacity * 100.0))
                .font(ty::mono_compact(k))
                .color(if layer.enabled {
                    theme.ink_muted
                } else {
                    theme.ink_faint
                }),
        );

        let lid_sel_row = lid_sel.clone();
        let select_btn = row()
            .key(format!("cl-select-{}", layer.id))
            .role("button")
            .label(format!("Select layer {}", layer.name))
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .min_h(36.0)
            .pl(space::SM)
            .pr(space::MD)
            .py(space::XS)
            .items_center()
            .justify_between()
            .gap(space::SM)
            .cursor(Cursor::Default)
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .gap(space::SM)
                    .child(
                        el().size(6.0, 6.0)
                            .radius(radius::circle(6.0))
                            .fill(if layer.enabled {
                                stage_dot_col
                            } else {
                                theme.ink_faint.alpha(0.3)
                            })
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    )
                    .child(
                        text(layer.name.clone())
                            .font(ty::control_label(k))
                            .color(if layer.enabled {
                                theme.ink
                            } else {
                                theme.ink_faint
                            })
                            .truncate_fade(),
                    ),
            )
            .child(right_meta)
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.studio.selected_creative_layer_id = Some(lid_sel.clone());
                s.studio.layer_blend_open = false;
                s.studio.layer_advanced_open = false;
                s.studio.blend_mode_picker_layer_id = None;
                s.studio.texture_picker_open = false;
                s.bump_inspector_rev();
            });

        let mut unselected_row = row()
            .key(format!("cl-row-{}", layer.id))
            .w_full()
            .min_h(36.0)
            .pl(space::MD)
            .items_center()
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .hover(theme.recessed_hover);
        unselected_row = match theme.cfg.card_surface {
            CardSurface::Shadow => unselected_row,
            CardSurface::Filled => unselected_row.border(border::HAIRLINE, theme.border),
            CardSurface::Outline => unselected_row.border(border::REGULAR, theme.border_strong),
        };
        return unselected_row
            .mark(MARK_CONTROL)
            .child(eye_chip)
            .child(select_btn)
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.studio.selected_creative_layer_id = Some(lid_sel_row.clone());
                s.studio.layer_blend_open = false;
                s.studio.layer_advanced_open = false;
                s.studio.blend_mode_picker_layer_id = None;
                s.studio.texture_picker_open = false;
                s.bump_inspector_rev();
            });
    }

    // Selected layer: calm 2-tier accordion card — header + Opacity + 1–2 primary controls upfront,
    // followed by `Blending & Range ▸` and `Advanced ▸` disclosures (zero features removed).
    let lid_up = layer.id.clone();
    let lid_dn = layer.id.clone();
    let lid_del = layer.id.clone();
    let lid_op = layer.id.clone();

    let collapse_chev = icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
        .color(theme.ink_muted)
        .icon_rotation(FRAC_PI_2)
        .a11y_hidden();

    let title_row = row()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(space::XS)
        .cursor(Cursor::Default)
        .role("button")
        .label(format!("Collapse {}", layer.name))
        .help("Click to collapse layer")
        .child(
            text(layer.name.clone())
                .font(ty::control_label_medium(k))
                .color(if layer.enabled {
                    theme.ink
                } else {
                    theme.ink_faint
                })
                .truncate_fade(),
        )
        .child(collapse_chev)
        .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            s.studio.selected_creative_layer_id = None;
            s.studio.layer_blend_open = false;
            s.studio.layer_advanced_open = false;
            s.studio.blend_mode_picker_layer_id = None;
            s.studio.texture_picker_open = false;
            s.bump_inspector_rev();
        });

    let top_row = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::XS)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(space::SM)
                .child(eye_chip)
                .child(
                    el().size(6.0, 6.0)
                        .radius(radius::circle(6.0))
                        .fill(if layer.enabled {
                            stage_dot_col
                        } else {
                            theme.ink_faint.alpha(0.3)
                        })
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(title_row),
        )
        .child(
            row()
                .items_center()
                .gap(1.0)
                .child(layer_row_icon_btn(
                    theme,
                    format!("cl-up-{}", layer.id),
                    &ICON_ARROW_UP,
                    "Move layer up",
                    theme.ink_muted,
                    idx == 0,
                    move |s: &mut AppState, tx| {
                        if idx > 0 {
                            s.apply_creative_layer_ops_tx(
                                &[CreativeLayerOp::Reorder {
                                    id: lid_up.clone(),
                                    new_index: idx - 1,
                                }],
                                "Moved Effect Layer Up",
                                tx,
                            );
                        }
                    },
                ))
                .child(layer_row_icon_btn(
                    theme,
                    format!("cl-dn-{}", layer.id),
                    &ICON_ARROW_DOWN,
                    "Move layer down",
                    theme.ink_muted,
                    idx + 1 >= total,
                    move |s: &mut AppState, tx| {
                        if idx + 1 < total {
                            s.apply_creative_layer_ops_tx(
                                &[CreativeLayerOp::Reorder {
                                    id: lid_dn.clone(),
                                    new_index: idx + 1,
                                }],
                                "Moved Effect Layer Down",
                                tx,
                            );
                        }
                    },
                ))
                .child(layer_row_icon_btn(
                    theme,
                    format!("cl-del-{}", layer.id),
                    &icons::CLOSE,
                    "Delete layer",
                    theme.danger,
                    false,
                    move |s: &mut AppState, tx| {
                        s.apply_creative_layer_ops_tx(
                            &[CreativeLayerOp::Remove {
                                id: lid_del.clone(),
                            }],
                            "Removed Effect Layer",
                            tx,
                        );
                    },
                )),
        );

    let op_capsule = StudioSlider::new(
        format!("cl-op-{}", layer.id),
        "Opacity",
        layer.opacity,
        0.0..=1.0,
        format!("{:.0}%", layer.opacity * 100.0),
    )
    .reset_val(1.0)
    .unipolar(true)
    .width(row_inner_w)
    .capsule_height(size::CAPSULE_SLIDER_H)
    .coalesce_recipe_undo(true)
    .on_change(move |s: &mut AppState, v, done, tx| {
        s.update_creative_layer_slider_tx(&lid_op, done, tx, |l| l.opacity = v);
    })
    .build(theme);

    StudioTheme::apply_shadows(
        col()
            .key(format!("cl-row-{}", layer.id))
            .w_full()
            .padding(space::MD)
            .gap(space::ROW_GAP)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.elevated_bg)
            .border(border::HAIRLINE, theme.accent.alpha(0.42))
            .mark(MARK_FLAT),
        &theme.pill_shadows,
    )
    .child(top_row)
    .child(op_capsule)
    .child(selected_layer_inspector(s, k, theme, layer, row_inner_w))
}

fn texture_display_name(id: &str) -> String {
    if let Some(spec) = find_builtin_texture_spec(id) {
        return spec.name.to_owned();
    }
    id.strip_prefix("user:")
        .unwrap_or(id)
        .replace(['_', '-'], " ")
}

fn texture_picker_list(
    s: &AppState,
    k: &Kit,
    theme: &StudioTheme,
    layer_id: &str,
    active_tex: &str,
    on_pick: fn(&mut CreativeLayer, String),
) -> El {
    let mut wrap = col()
        .key("studio-texture-picker")
        .w_full()
        .padding(space::SM)
        .gap(space::SM)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.border)
        .mark(MARK_FLAT);

    let build_group = |title: &'static str, items: Vec<(String, String)>| -> Option<El> {
        if items.is_empty() {
            return None;
        }
        let mut grid = col()
            .w_full()
            .gap(space::XS)
            .child(text(title).font(ty::group_label(k)).color(theme.ink_faint));
        for chunk in items.chunks(2) {
            let mut r = row().w_full().gap(space::XS);
            for (tid, name) in chunk {
                let is_sel = tid == active_tex;
                let lid = layer_id.to_owned();
                let tid_c = tid.clone();
                r = r.child(
                    row()
                        .key(format!("tex-pick-{tid}"))
                        .role("radio")
                        .label(name.clone())
                        .checked(is_sel)
                        .cursor(Cursor::Default)
                        .focusable(true)
                        .press_scale(0.98)
                        .grow(1.0)
                        .min_w(0.0)
                        .h(24.0)
                        .px(space::SM)
                        .items_center()
                        .radius(theme.thumb_radius)
                        .continuous_corners()
                        .fill(if is_sel {
                            theme.accent_soft
                        } else {
                            theme.elevated_bg
                        })
                        .hover(theme.recessed_hover)
                        .border(
                            border::HAIRLINE,
                            if is_sel {
                                theme.accent.alpha(0.45)
                            } else {
                                theme.border
                            },
                        )
                        .mark(if is_sel { MARK_PILL } else { MARK_CONTROL })
                        .child(
                            text(name.clone())
                                .font(if is_sel {
                                    ty::button_compact(k)
                                } else {
                                    ty::button_compact_rest(k)
                                })
                                .color(if is_sel { theme.accent } else { theme.ink })
                                .truncate_fade(),
                        )
                        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                            s.studio.texture_picker_open = false;
                            let tid_label = tid_c.clone();
                            s.mutate_creative_layer_tx(
                                &lid,
                                format!("Texture: {tid_label}"),
                                tx,
                                |l| on_pick(l, tid_c.clone()),
                            );
                        }),
                );
            }
            if chunk.len() == 1 {
                r = r.child(el().grow(1.0).min_w(0.0).a11y_hidden());
            }
            grid = grid.child(r);
        }
        Some(grid)
    };

    let builtin_items: Vec<(String, String)> = BUILTIN_TEXTURE_SPECS
        .iter()
        .map(|spec| (spec.id.to_owned(), spec.name.to_owned()))
        .collect();
    if let Some(g) = build_group("Papers & Grain (14)", builtin_items) {
        wrap = wrap.child(g);
    }

    let proc_items: Vec<(String, String)> = PROCEDURAL_TEXTURE_SPECS
        .iter()
        .map(|spec| (spec.id.to_owned(), spec.name.to_owned()))
        .collect();
    if let Some(g) = build_group("Procedural", proc_items) {
        wrap = wrap.child(g);
    }

    let user_items: Vec<(String, String)> = s
        .studio
        .user_textures
        .iter()
        .map(|desc| (desc.id.clone(), desc.name.clone()))
        .collect();
    if let Some(g) = build_group("My Textures", user_items) {
        wrap = wrap.child(g);
    }

    wrap
}

/// Compact 28pt disclosure row tailored for Effect Layer sub-sections (`Blending & Range ▸`
/// and `Advanced ▸`) supporting custom active badges (`Multiply`, `Blend-If`, `1 Mask`, etc.).
fn layer_disclosure_row(
    theme: &StudioTheme,
    key: &'static str,
    label: &'static str,
    is_open: bool,
    active_badge: Option<String>,
    neutral_hint: Option<String>,
    on_toggle: impl Fn(&mut AppState) + 'static,
) -> El {
    let k = &theme.kit;
    let is_active = active_badge.is_some();
    let chev = icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
        .color(theme.ink_muted)
        .icon_rotation(if is_open { FRAC_PI_2 } else { 0.0 })
        .motion(Spring::new(0.20, 0.06))
        .a11y_hidden();

    let mut right = row().items_center().gap(space::XS);
    if let Some(badge_text) = active_badge {
        right = right.child(
            row()
                .items_center()
                .gap(space::XS)
                .px(space::SM)
                .h(18.0)
                .radius(radius::circle(18.0))
                .fill(theme.accent_soft)
                .border(border::HAIRLINE, theme.accent.alpha(0.32))
                .mark(MARK_FLAT)
                .child(
                    el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                        .radius(radius::circle(size::MODIFIED_DOT))
                        .fill(theme.accent)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(badge_text)
                        .font(ty::badge_label(k))
                        .color(theme.accent)
                        .truncate_fade(),
                ),
        );
    } else if let Some(hint) = neutral_hint {
        right = right.child(
            text(hint)
                .font(ty::caption(k))
                .color(theme.ink_faint)
                .truncate_fade(),
        );
    }

    let emphasized = is_open || is_active;
    let base = row()
        .key(key)
        .role("button")
        .label(format!("Toggle {label}"))
        .expanded(is_open)
        .focusable(true)
        .press_scale(0.99)
        .w_full()
        .h(30.0)
        .px(space::LG)
        .items_center()
        .justify_between()
        .gap(space::SM)
        .hover(theme.recessed_hover)
        .child(
            row().items_center().gap(space::SM).child(chev).child(
                text(label)
                    .font(if emphasized {
                        ty::control_label_medium(k)
                    } else {
                        ty::control_label(k)
                    })
                    .color(if emphasized {
                        theme.ink
                    } else {
                        theme.ink_muted
                    }),
            ),
        )
        .child(right)
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            on_toggle(s);
        });

    theme.apply_recessed_field(base).mark(MARK_CONTROL)
}

/// Counts how many expert `Advanced ▸` controls differ from neutral defaults so the
/// disclosure header always surfaces active edits (`DESIGN.md §5.3`).
fn layer_advanced_modified_count(kind: &CreativeLayerKind) -> usize {
    match kind {
        CreativeLayerKind::TextureStack {
            mode,
            contrast,
            tint_strength,
            ..
        } => {
            usize::from(!matches!(mode, TextureStackMode::PaperBurn))
                + usize::from(contrast.abs() > 0.02)
                + usize::from(*tint_strength > 0.02)
        }
        CreativeLayerKind::BaseSubstrate {
            halftone_opacity,
            scale,
            ..
        } => {
            usize::from((*halftone_opacity - 0.10).abs() > 0.02)
                + usize::from((*scale - 1.0).abs() > 0.02)
        }
        CreativeLayerKind::Halation {
            threshold,
            red_shift,
            ..
        } => {
            usize::from((*threshold - 1.0).abs() > 0.06)
                + usize::from((*red_shift - 0.75).abs() > 0.05)
        }
        CreativeLayerKind::Bloom {
            threshold, warmth, ..
        } => usize::from((*threshold - 1.0).abs() > 0.06) + usize::from(warmth.abs() > 0.05),
        CreativeLayerKind::LensBlur {
            feather, tilt_deg, ..
        } => usize::from((*feather - 0.5).abs() > 0.04) + usize::from(tilt_deg.abs() > 1.0),
        CreativeLayerKind::ChromaticDispersion {
            angle_deg,
            cyan_red_balance,
            ..
        } => usize::from(angle_deg.abs() > 1.0) + usize::from(cyan_red_balance.abs() > 0.04),
        CreativeLayerKind::TonalHeadroom {
            shadow_range_hi,
            highlight_range_lo,
            ..
        } => {
            usize::from((*shadow_range_hi - 71.0 / 255.0).abs() > 0.02)
                + usize::from((*highlight_range_lo - 61.0 / 255.0).abs() > 0.02)
        }
        CreativeLayerKind::AnalogGrain {
            roughness,
            color_chroma,
            ..
        } => {
            usize::from((*roughness - 0.52).abs() > 0.05)
                + usize::from((*color_chroma - 0.22).abs() > 0.05)
        }
        CreativeLayerKind::DustAndScratches {
            hair_density, size, ..
        } => {
            usize::from((*hair_density - 0.12).abs() > 0.04)
                + usize::from((*size - 0.5).abs() > 0.06)
        }
        CreativeLayerKind::LightLeak {
            spread, angle_deg, ..
        } => usize::from((*spread - 0.5).abs() > 0.05) + usize::from(angle_deg.abs() > 2.0),
        CreativeLayerKind::FilmLut {
            shadow_toe_crush,
            matte_white_cap,
            ..
        } => {
            usize::from((*shadow_toe_crush - 0.05).abs() > 0.02)
                + usize::from((*matte_white_cap - 0.95).abs() > 0.02)
        }
        CreativeLayerKind::GradientMap { .. } => 0,
        CreativeLayerKind::Halftone {
            angle_deg,
            contrast,
            color_mix,
            ..
        } => {
            usize::from((*angle_deg - 45.0).abs() > 1.0)
                + usize::from((*contrast - 0.52).abs() > 0.05)
                + usize::from((*color_mix - 0.45).abs() > 0.05)
        }
        CreativeLayerKind::BorderFrame {
            roughness,
            inner_shadow,
            ..
        } => {
            usize::from((*roughness - 0.18).abs() > 0.05)
                + usize::from((*inner_shadow - 0.16).abs() > 0.05)
        }
    }
}

/// Builds Tier 1 upfront primary controls (strictly 1–2 primary feel controls per layer kind).
fn layer_primary_controls(
    s: &AppState,
    k: &Kit,
    theme: &StudioTheme,
    layer: &CreativeLayer,
    w: f32,
) -> Vec<El> {
    let lid = layer.id.clone();
    let mut out = Vec::new();

    match &layer.kind {
        CreativeLayerKind::TextureStack {
            texture_id, scale, ..
        } => {
            let tex_open = s.studio.texture_picker_open;
            let tex_btn = row()
                .key("btn-cl-tex-picker")
                .role("button")
                .label(format!("Texture: {}", texture_display_name(texture_id)))
                .cursor(Cursor::Default)
                .focusable(true)
                .press_scale(0.99)
                .w_full()
                .h(size::CAPSULE_SLIDER_H)
                .px(space::LG)
                .items_center()
                .justify_between()
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.capsule_bg)
                .hover(theme.capsule_hover)
                .border(
                    border::HAIRLINE,
                    if tex_open {
                        theme.accent.alpha(0.5)
                    } else {
                        theme.border
                    },
                )
                .mark(MARK_CONTROL)
                .child(
                    text("Texture")
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                )
                .child(
                    text(format!("{} ▾", texture_display_name(texture_id)))
                        .font(ty::button_compact(k))
                        .color(theme.ink)
                        .truncate_fade(),
                )
                .on_press(|s: &mut AppState| {
                    s.studio.texture_picker_open = !s.studio.texture_picker_open;
                    s.bump_inspector_rev();
                });

            out.push(tex_btn);
            if tex_open {
                out.push(texture_picker_list(
                    s,
                    k,
                    theme,
                    &lid,
                    texture_id,
                    |l, new_tex| {
                        if let CreativeLayerKind::TextureStack { texture_id, .. } = &mut l.kind {
                            *texture_id = new_tex;
                        }
                    },
                ));
            }
            out.push(
                StudioSlider::new(
                    "cl-tex-scale",
                    "Scale",
                    scale.log2(),
                    TEXTURE_SCALE_STOPS,
                    format!("{scale:.2}×"),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid, done, tx, |l| {
                        if let CreativeLayerKind::TextureStack { scale, .. } = &mut l.kind {
                            *scale = v.exp2();
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::BaseSubstrate {
            grain_opacity,
            paper_texture_id,
            paper_opacity,
            ..
        } => {
            let tex_open = s.studio.texture_picker_open;
            let tex_btn = row()
                .key("btn-cl-sub-tex-picker")
                .role("button")
                .label(format!("Paper: {}", texture_display_name(paper_texture_id)))
                .cursor(Cursor::Default)
                .focusable(true)
                .w_full()
                .h(size::CAPSULE_SLIDER_H)
                .px(space::LG)
                .items_center()
                .justify_between()
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.capsule_bg)
                .hover(theme.capsule_hover)
                .border(border::HAIRLINE, theme.border)
                .mark(MARK_CONTROL)
                .child(
                    text("Paper Tooth")
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                )
                .child(
                    text(format!("{} ▾", texture_display_name(paper_texture_id)))
                        .font(ty::button_compact(k))
                        .color(theme.ink)
                        .truncate_fade(),
                )
                .on_press(|s: &mut AppState| {
                    s.studio.texture_picker_open = !s.studio.texture_picker_open;
                    s.bump_inspector_rev();
                });

            out.push(tex_btn);
            if tex_open {
                out.push(texture_picker_list(
                    s,
                    k,
                    theme,
                    &lid,
                    paper_texture_id,
                    |l, new_tex| {
                        if let CreativeLayerKind::BaseSubstrate {
                            paper_texture_id, ..
                        } = &mut l.kind
                        {
                            *paper_texture_id = new_tex;
                        }
                    },
                ));
            }
            let (lid1, lid2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-sub-grain",
                    "Organic Grain",
                    *grain_opacity,
                    0.0..=1.0,
                    format!("{:.0}%", grain_opacity * 100.0),
                )
                .reset_val(0.45)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid1, done, tx, |l| {
                        if let CreativeLayerKind::BaseSubstrate { grain_opacity, .. } = &mut l.kind
                        {
                            *grain_opacity = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-sub-paper",
                    "Paper Tooth",
                    *paper_opacity,
                    0.0..=1.0,
                    format!("{:.0}%", paper_opacity * 100.0),
                )
                .reset_val(0.30)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid2, done, tx, |l| {
                        if let CreativeLayerKind::BaseSubstrate { paper_opacity, .. } = &mut l.kind
                        {
                            *paper_opacity = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::Halation { amount, radius, .. } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-hal-amt",
                    "Amount",
                    *amount,
                    0.0..=2.0,
                    format!("{:.0}%", amount * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::Halation { amount, .. } = &mut l.kind {
                            *amount = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-hal-rad",
                    "Radius",
                    *radius,
                    0.05..=2.0,
                    format!("{radius:.2}"),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::Halation { radius, .. } = &mut l.kind {
                            *radius = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::Bloom { amount, radius, .. } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-blm-amt",
                    "Amount",
                    *amount,
                    0.0..=2.0,
                    format!("{:.0}%", amount * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::Bloom { amount, .. } = &mut l.kind {
                            *amount = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-blm-rad",
                    "Radius",
                    *radius,
                    0.05..=2.0,
                    format!("{radius:.2}"),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::Bloom { radius, .. } = &mut l.kind {
                            *radius = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::LensBlur {
            amount,
            focus_radius,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-lb-amt",
                    "Blur Amount",
                    *amount,
                    0.0..=1.0,
                    format!("{:.0}%", amount * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::LensBlur { amount, .. } = &mut l.kind {
                            *amount = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-lb-rad",
                    "Focus Radius",
                    *focus_radius,
                    0.05..=1.0,
                    format!("{:.0}%", focus_radius * 100.0),
                )
                .reset_val(0.35)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::LensBlur { focus_radius, .. } = &mut l.kind {
                            *focus_radius = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::ChromaticDispersion {
            amount,
            radial_falloff,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-cd-amt",
                    "Dispersion",
                    *amount,
                    0.0..=1.0,
                    format!("{:.0}%", amount * 100.0),
                )
                .reset_val(0.25)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::ChromaticDispersion { amount, .. } = &mut l.kind {
                            *amount = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-cd-rad",
                    "Edge Falloff",
                    *radial_falloff,
                    0.0..=1.0,
                    format!("{:.0}%", radial_falloff * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::ChromaticDispersion { radial_falloff, .. } =
                            &mut l.kind
                        {
                            *radial_falloff = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::TonalHeadroom {
            shadow_lift,
            highlight_pull,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-hr-slift",
                    "Shadow Lift",
                    *shadow_lift,
                    0.0..=1.0,
                    format!("{:.0}%", shadow_lift * 100.0),
                )
                .reset_val(0.22)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::TonalHeadroom { shadow_lift, .. } = &mut l.kind {
                            *shadow_lift = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-hr-hpull",
                    "Highlight Pull",
                    *highlight_pull,
                    0.0..=1.0,
                    format!("{:.0}%", highlight_pull * 100.0),
                )
                .reset_val(0.18)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::TonalHeadroom { highlight_pull, .. } = &mut l.kind
                        {
                            *highlight_pull = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::AnalogGrain {
            amount,
            size: gsize,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-gr-amt",
                    "Grain Amount",
                    *amount,
                    0.0..=1.0,
                    format!("{:.0}%", amount * 100.0),
                )
                .reset_val(0.30)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::AnalogGrain { amount, .. } = &mut l.kind {
                            *amount = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-gr-size",
                    "Grain Size",
                    *gsize,
                    0.0..=1.0,
                    format!("{:.0}%", gsize * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::AnalogGrain { size, .. } = &mut l.kind {
                            *size = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::DustAndScratches {
            dust_density,
            scratch_density,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-ds-dust",
                    "Dust Specks",
                    *dust_density,
                    0.0..=1.0,
                    format!("{:.0}%", dust_density * 100.0),
                )
                .reset_val(0.25)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::DustAndScratches { dust_density, .. } =
                            &mut l.kind
                        {
                            *dust_density = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-ds-scr",
                    "Scratches",
                    *scratch_density,
                    0.0..=1.0,
                    format!("{:.0}%", scratch_density * 100.0),
                )
                .reset_val(0.10)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::DustAndScratches {
                            scratch_density, ..
                        } = &mut l.kind
                        {
                            *scratch_density = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::LightLeak { style, amount, .. } => {
            let lid_st = lid.clone();
            out.push(
                StudioSegmented::new(
                    "cl-leak-style",
                    *style,
                    vec![
                        StudioSegment::new(LightLeakStyle::CornerGlow, "Corner"),
                        StudioSegment::new(LightLeakStyle::EdgeStreak, "Streak"),
                        StudioSegment::new(LightLeakStyle::DualEdge, "Dual"),
                        StudioSegment::new(LightLeakStyle::BurnStrip, "Burn"),
                    ],
                )
                .compact(true)
                .full_width(true)
                .aria_label("Light leak style")
                .on_select(move |s: &mut AppState, st, tx| {
                    s.mutate_creative_layer_tx(&lid_st, "Updated Light Leak Style", tx, |l| {
                        if let CreativeLayerKind::LightLeak { style, .. } = &mut l.kind {
                            *style = st;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-leak-amt",
                    "Intensity",
                    *amount,
                    0.0..=1.5,
                    format!("{:.0}%", amount * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid, done, tx, |l| {
                        if let CreativeLayerKind::LightLeak { amount, .. } = &mut l.kind {
                            *amount = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::FilmLut {
            profile_id,
            strength,
            ..
        } => {
            let profiles: &[(&str, &str)] = &[
                ("warm_portra", "Portra"),
                ("classic_chrome", "Chrome"),
                ("tungsten_cine", "Tungsten"),
                ("acros_mono", "Acros"),
                ("vivid_velvia", "Velvia"),
                ("editorial_neutral", "Editorial"),
            ];
            let mut prof_row = row().w_full().gap(space::XS).flex_wrap();
            for &(pid, label) in profiles {
                let is_sel = profile_id == pid;
                let lid_p = lid.clone();
                prof_row = prof_row.child(studio_chip(
                    k,
                    theme,
                    format!("cl-lut-prof-{pid}"),
                    label,
                    is_sel,
                    move |s: &mut AppState, tx| {
                        s.mutate_creative_layer_tx(
                            &lid_p,
                            format!("Film Profile: {label}"),
                            tx,
                            |l| {
                                if let CreativeLayerKind::FilmLut { profile_id, .. } = &mut l.kind {
                                    *profile_id = pid.to_owned();
                                }
                            },
                        );
                    },
                ));
            }
            out.push(prof_row);
            out.push(
                StudioSlider::new(
                    "cl-lut-str",
                    "Strength",
                    *strength,
                    0.0..=1.0,
                    format!("{:.0}%", strength * 100.0),
                )
                .reset_val(1.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid, done, tx, |l| {
                        if let CreativeLayerKind::FilmLut { strength, .. } = &mut l.kind {
                            *strength = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::GradientMap { preserve_luma, .. } => {
            let palettes: &[(&str, [[f32; 3]; 3])] = &[
                (
                    "Sepia",
                    [[0.09, 0.06, 0.04], [0.54, 0.43, 0.34], [0.97, 0.93, 0.85]],
                ),
                (
                    "Cyanotype",
                    [[0.03, 0.09, 0.22], [0.16, 0.38, 0.58], [0.95, 0.94, 0.89]],
                ),
                (
                    "Platinum",
                    [[0.05, 0.05, 0.06], [0.47, 0.46, 0.44], [0.94, 0.93, 0.90]],
                ),
                (
                    "Risograph",
                    [[0.08, 0.14, 0.34], [0.85, 0.24, 0.22], [0.98, 0.95, 0.86]],
                ),
            ];
            let mut pal_row = row().w_full().gap(space::XS).flex_wrap();
            for &(name, cols) in palettes {
                let lid_g = lid.clone();
                pal_row = pal_row.child(studio_chip(
                    k,
                    theme,
                    format!("cl-gmap-{name}"),
                    name,
                    false,
                    move |s: &mut AppState, tx| {
                        s.mutate_creative_layer_tx(
                            &lid_g,
                            format!("Gradient Map: {name}"),
                            tx,
                            |l| {
                                if let CreativeLayerKind::GradientMap { stops, .. } = &mut l.kind {
                                    *stops = vec![
                                        GradientStop::new(0.0, cols[0]),
                                        GradientStop::new(0.5, cols[1]),
                                        GradientStop::new(1.0, cols[2]),
                                    ];
                                }
                            },
                        );
                    },
                ));
            }
            out.push(pal_row);
            out.push(
                StudioSlider::new(
                    "cl-gmap-luma",
                    "Keep Brightness",
                    *preserve_luma,
                    0.0..=1.0,
                    format!("{:.0}%", preserve_luma * 100.0),
                )
                .reset_val(0.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid, done, tx, |l| {
                        if let CreativeLayerKind::GradientMap { preserve_luma, .. } = &mut l.kind {
                            *preserve_luma = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::Halftone {
            pattern, frequency, ..
        } => {
            let lid_p = lid.clone();
            out.push(
                StudioSegmented::new(
                    "cl-ht-pattern",
                    *pattern,
                    vec![
                        StudioSegment::new(HalftonePattern::Dot, "Dot"),
                        StudioSegment::new(HalftonePattern::Line, "Line"),
                        StudioSegment::new(HalftonePattern::Crosshatch, "Cross"),
                    ],
                )
                .compact(true)
                .full_width(true)
                .aria_label("Halftone pattern")
                .on_select(move |s: &mut AppState, pat, tx| {
                    s.mutate_creative_layer_tx(&lid_p, "Updated Halftone Pattern", tx, |l| {
                        if let CreativeLayerKind::Halftone { pattern, .. } = &mut l.kind {
                            *pattern = pat;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-ht-freq",
                    "Frequency",
                    *frequency,
                    16.0..=300.0,
                    format!("{frequency:.0} lpi"),
                )
                .reset_val(120.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid, done, tx, |l| {
                        if let CreativeLayerKind::Halftone { frequency, .. } = &mut l.kind {
                            *frequency = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::BorderFrame { style, width, .. } => {
            let lid_b = lid.clone();
            out.push(
                StudioSegmented::new(
                    "cl-border-style",
                    *style,
                    vec![
                        StudioSegment::new(BorderStyle::CleanFrame, "Clean"),
                        StudioSegment::new(BorderStyle::FilmRebate, "Rebate"),
                        StudioSegment::new(BorderStyle::Polaroid, "Polaroid"),
                        StudioSegment::new(BorderStyle::DeckledPaper, "Deckled"),
                    ],
                )
                .compact(true)
                .full_width(true)
                .aria_label("Border frame style")
                .on_select(move |s: &mut AppState, st, tx| {
                    s.mutate_creative_layer_tx(&lid_b, "Updated Border Style", tx, |l| {
                        if let CreativeLayerKind::BorderFrame { style, .. } = &mut l.kind {
                            *style = st;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-bf-width",
                    "Border Width",
                    *width,
                    0.005..=0.20,
                    format!("{:.1}%", width * 100.0),
                )
                .reset_val(0.045)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid, done, tx, |l| {
                        if let CreativeLayerKind::BorderFrame { width, .. } = &mut l.kind {
                            *width = v;
                        }
                    });
                })
                .build(theme),
            );
        }
    }

    out
}

/// Builds Tier 2 expert controls housed inside `Advanced ▸` (preserving 100% of parameters).
fn layer_advanced_controls(k: &Kit, theme: &StudioTheme, layer: &CreativeLayer, w: f32) -> Vec<El> {
    let lid = layer.id.clone();
    let mut out = Vec::new();

    match &layer.kind {
        CreativeLayerKind::TextureStack {
            mode,
            contrast,
            tint,
            tint_strength,
            ..
        } => {
            let cur_mode_idx: u8 = match mode {
                TextureStackMode::ScreenDiff => 0,
                TextureStackMode::PaperBurn => 1,
                TextureStackMode::SoftWeave => 2,
                TextureStackMode::Single | TextureStackMode::Custom { .. } => 3,
            };
            let lid_mode = lid.clone();
            out.push(
                StudioSegmented::new(
                    "cl-tex-stack-mode",
                    cur_mode_idx,
                    vec![
                        StudioSegment::new(0u8, "Dual Grain"),
                        StudioSegment::new(1u8, "Paper Burn"),
                        StudioSegment::new(2u8, "Soft Weave"),
                        StudioSegment::new(3u8, "Single"),
                    ],
                )
                .compact(true)
                .full_width(true)
                .aria_label("Texture blend pattern")
                .on_select(move |s: &mut AppState, val, tx| {
                    let next_mode = match val {
                        0 => TextureStackMode::ScreenDiff,
                        1 => TextureStackMode::PaperBurn,
                        2 => TextureStackMode::SoftWeave,
                        _ => TextureStackMode::Single,
                    };
                    s.mutate_creative_layer_tx(&lid_mode, "Updated Texture Stack Mode", tx, |l| {
                        if let CreativeLayerKind::TextureStack { mode, .. } = &mut l.kind {
                            *mode = next_mode;
                        }
                    });
                })
                .build(theme),
            );

            let lid_c = lid.clone();
            let lid_ts = lid.clone();
            out.push(
                StudioSlider::new(
                    "cl-tex-contrast",
                    "Texture Contrast",
                    *contrast,
                    -1.0..=1.0,
                    format!("{:+.0}", contrast * 100.0),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid_c, done, tx, |l| {
                        if let CreativeLayerKind::TextureStack { contrast, .. } = &mut l.kind {
                            *contrast = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-tex-tint-strength",
                    "Paper Tint Strength",
                    *tint_strength,
                    0.0..=1.0,
                    format!("{:.0}%", tint_strength * 100.0),
                )
                .reset_val(0.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid_ts, done, tx, |l| {
                        if let CreativeLayerKind::TextureStack { tint_strength, .. } = &mut l.kind {
                            *tint_strength = v;
                        }
                    });
                })
                .build(theme),
            );

            let tints: &[(&str, [f32; 3])] = &[
                ("Neutral", [1.0, 1.0, 1.0]),
                ("Parchment", [1.0, 0.96, 0.89]),
                ("Selenium", [0.97, 0.94, 0.92]),
                ("Cyan", [0.89, 0.97, 1.0]),
            ];
            let mut tint_row = row().w_full().gap(space::XS);
            for &(name, rgb) in tints {
                let is_sel = (tint[0] - rgb[0]).abs() < 0.03
                    && (tint[1] - rgb[1]).abs() < 0.03
                    && (tint[2] - rgb[2]).abs() < 0.03;
                let lid_t = lid.clone();
                tint_row = tint_row.child(
                    row()
                        .key(format!("cl-tint-{name}"))
                        .role("radio")
                        .label(format!("Tint {name}"))
                        .checked(is_sel)
                        .cursor(Cursor::Default)
                        .focusable(true)
                        .press_scale(0.97)
                        .grow(1.0)
                        .min_w(0.0)
                        .h(24.0)
                        .px(space::XS)
                        .center()
                        .gap(space::XS)
                        .radius(theme.pill_radius)
                        .continuous_corners()
                        .fill(if is_sel {
                            theme.accent_soft
                        } else {
                            theme.recessed_bg
                        })
                        .hover(theme.recessed_hover)
                        .border(
                            border::HAIRLINE,
                            if is_sel {
                                theme.accent.alpha(0.45)
                            } else {
                                theme.border
                            },
                        )
                        .mark(if is_sel { MARK_PILL } else { MARK_CONTROL })
                        .child(tiny_swatch_dot(theme, rgb, 8.0))
                        .child(
                            text(name)
                                .font(if is_sel {
                                    ty::button_compact(k)
                                } else {
                                    ty::button_compact_rest(k)
                                })
                                .color(if is_sel {
                                    theme.accent
                                } else {
                                    theme.ink_muted
                                })
                                .truncate_fade(),
                        )
                        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                            s.mutate_creative_layer_tx(
                                &lid_t,
                                format!("Paper Tint: {name}"),
                                tx,
                                |l| {
                                    if let CreativeLayerKind::TextureStack {
                                        tint,
                                        tint_strength,
                                        ..
                                    } = &mut l.kind
                                    {
                                        *tint = rgb;
                                        if *tint_strength < 0.05 && name != "Neutral" {
                                            *tint_strength = 0.18;
                                        }
                                    }
                                },
                            );
                        }),
                );
            }
            out.push(tint_row);
        }

        CreativeLayerKind::BaseSubstrate {
            halftone_opacity,
            scale,
            ..
        } => {
            let (lid3, lid4) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-sub-half",
                    "Halftone Screen",
                    *halftone_opacity,
                    0.0..=1.0,
                    format!("{:.0}%", halftone_opacity * 100.0),
                )
                .reset_val(0.15)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid3, done, tx, |l| {
                        if let CreativeLayerKind::BaseSubstrate {
                            halftone_opacity, ..
                        } = &mut l.kind
                        {
                            *halftone_opacity = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-sub-scale",
                    "Scale",
                    scale.log2(),
                    TEXTURE_SCALE_STOPS,
                    format!("{scale:.2}×"),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid4, done, tx, |l| {
                        if let CreativeLayerKind::BaseSubstrate { scale, .. } = &mut l.kind {
                            *scale = v.exp2();
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::Halation {
            threshold,
            red_shift,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-hal-thr",
                    "Threshold",
                    *threshold,
                    0.1..=3.0,
                    format!("{threshold:.2}"),
                )
                .reset_val(1.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::Halation { threshold, .. } = &mut l.kind {
                            *threshold = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-hal-red",
                    "Red Shift",
                    *red_shift,
                    0.0..=1.0,
                    format!("{:.0}%", red_shift * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::Halation { red_shift, .. } = &mut l.kind {
                            *red_shift = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::Bloom {
            threshold, warmth, ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-blm-thr",
                    "Threshold",
                    *threshold,
                    0.05..=3.0,
                    format!("{threshold:.2}"),
                )
                .reset_val(1.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::Bloom { threshold, .. } = &mut l.kind {
                            *threshold = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-blm-warm",
                    "Warmth",
                    *warmth,
                    -1.0..=1.0,
                    format!("{:+.0}", warmth * 100.0),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::Bloom { warmth, .. } = &mut l.kind {
                            *warmth = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::LensBlur {
            feather, tilt_deg, ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-lb-fth",
                    "Feather",
                    *feather,
                    0.05..=1.0,
                    format!("{:.0}%", feather * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::LensBlur { feather, .. } = &mut l.kind {
                            *feather = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-lb-tilt",
                    "Tilt Angle",
                    *tilt_deg,
                    -90.0..=90.0,
                    format!("{tilt_deg:+.0}°"),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::LensBlur { tilt_deg, .. } = &mut l.kind {
                            *tilt_deg = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::ChromaticDispersion {
            angle_deg,
            cyan_red_balance,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-cd-ang",
                    "Prism Angle",
                    *angle_deg,
                    -180.0..=180.0,
                    format!("{angle_deg:+.0}°"),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::ChromaticDispersion { angle_deg, .. } =
                            &mut l.kind
                        {
                            *angle_deg = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-cd-bal",
                    "Cyan / Red",
                    *cyan_red_balance,
                    -1.0..=1.0,
                    format!("{:+.0}", cyan_red_balance * 100.0),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::ChromaticDispersion {
                            cyan_red_balance, ..
                        } = &mut l.kind
                        {
                            *cyan_red_balance = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::TonalHeadroom {
            shadow_range_hi,
            highlight_range_lo,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-hr-shi",
                    "Shadow Range",
                    *shadow_range_hi,
                    0.05..=0.6,
                    format!("{:.0}%", shadow_range_hi * 100.0),
                )
                .reset_val(71.0 / 255.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::TonalHeadroom {
                            shadow_range_hi, ..
                        } = &mut l.kind
                        {
                            *shadow_range_hi = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-hr-hlo",
                    "Highlight Range",
                    *highlight_range_lo,
                    0.15..=0.95,
                    format!("{:.0}%", highlight_range_lo * 100.0),
                )
                .reset_val(61.0 / 255.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::TonalHeadroom {
                            highlight_range_lo, ..
                        } = &mut l.kind
                        {
                            *highlight_range_lo = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::AnalogGrain {
            roughness,
            color_chroma,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-gr-rough",
                    "Roughness",
                    *roughness,
                    0.0..=1.0,
                    format!("{:.0}%", roughness * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::AnalogGrain { roughness, .. } = &mut l.kind {
                            *roughness = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-gr-chroma",
                    "Color Grain",
                    *color_chroma,
                    0.0..=1.0,
                    format!("{:.0}%", color_chroma * 100.0),
                )
                .reset_val(0.25)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::AnalogGrain { color_chroma, .. } = &mut l.kind {
                            *color_chroma = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::DustAndScratches {
            hair_density,
            size: dsize,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-ds-hair",
                    "Emulsion Hairs",
                    *hair_density,
                    0.0..=1.0,
                    format!("{:.0}%", hair_density * 100.0),
                )
                .reset_val(0.12)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::DustAndScratches { hair_density, .. } =
                            &mut l.kind
                        {
                            *hair_density = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-ds-size",
                    "Particle Size",
                    *dsize,
                    0.1..=2.0,
                    format!("{dsize:.2}×"),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::DustAndScratches { size, .. } = &mut l.kind {
                            *size = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::LightLeak {
            spread, angle_deg, ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-leak-spr",
                    "Spread",
                    *spread,
                    0.05..=1.5,
                    format!("{:.0}%", spread * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::LightLeak { spread, .. } = &mut l.kind {
                            *spread = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-leak-ang",
                    "Angle",
                    *angle_deg,
                    -180.0..=180.0,
                    format!("{angle_deg:+.0}°"),
                )
                .reset_val(0.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::LightLeak { angle_deg, .. } = &mut l.kind {
                            *angle_deg = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::FilmLut {
            shadow_toe_crush,
            matte_white_cap,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-lut-toe",
                    "Deep Blacks",
                    *shadow_toe_crush,
                    0.0..=0.25,
                    format!("{:.0}%", shadow_toe_crush * 100.0),
                )
                .reset_val(0.06)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::FilmLut {
                            shadow_toe_crush, ..
                        } = &mut l.kind
                        {
                            *shadow_toe_crush = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-lut-cap",
                    "Matte Highlights",
                    *matte_white_cap,
                    0.75..=1.0,
                    format!("{:.0}%", matte_white_cap * 100.0),
                )
                .reset_val(0.96)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::FilmLut {
                            matte_white_cap, ..
                        } = &mut l.kind
                        {
                            *matte_white_cap = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::GradientMap { .. } => {}

        CreativeLayerKind::Halftone {
            angle_deg,
            contrast,
            color_mix,
            ..
        } => {
            let (l1, l2, l3) = (lid.clone(), lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-ht-ang",
                    "Screen Angle",
                    *angle_deg,
                    -90.0..=90.0,
                    format!("{angle_deg:+.0}°"),
                )
                .reset_val(45.0)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::Halftone { angle_deg, .. } = &mut l.kind {
                            *angle_deg = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-ht-con",
                    "Contrast",
                    *contrast,
                    0.0..=1.0,
                    format!("{:.0}%", contrast * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::Halftone { contrast, .. } = &mut l.kind {
                            *contrast = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-ht-mix",
                    "Color Mix",
                    *color_mix,
                    0.0..=1.0,
                    format!("{:.0}%", color_mix * 100.0),
                )
                .reset_val(0.5)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l3, done, tx, |l| {
                        if let CreativeLayerKind::Halftone { color_mix, .. } = &mut l.kind {
                            *color_mix = v;
                        }
                    });
                })
                .build(theme),
            );
        }

        CreativeLayerKind::BorderFrame {
            roughness,
            inner_shadow,
            ..
        } => {
            let (l1, l2) = (lid.clone(), lid);
            out.push(
                StudioSlider::new(
                    "cl-bf-rough",
                    "Edge Roughness",
                    *roughness,
                    0.0..=1.0,
                    format!("{:.0}%", roughness * 100.0),
                )
                .reset_val(0.2)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l1, done, tx, |l| {
                        if let CreativeLayerKind::BorderFrame { roughness, .. } = &mut l.kind {
                            *roughness = v;
                        }
                    });
                })
                .build(theme),
            );
            out.push(
                StudioSlider::new(
                    "cl-bf-shad",
                    "Inner Shadow",
                    *inner_shadow,
                    0.0..=1.0,
                    format!("{:.0}%", inner_shadow * 100.0),
                )
                .reset_val(0.15)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l2, done, tx, |l| {
                        if let CreativeLayerKind::BorderFrame { inner_shadow, .. } = &mut l.kind {
                            *inner_shadow = v;
                        }
                    });
                })
                .build(theme),
            );
        }
    }

    out
}

fn selected_layer_inspector(
    s: &AppState,
    k: &Kit,
    theme: &StudioTheme,
    layer: &CreativeLayer,
    w: f32,
) -> El {
    let lid = layer.id.clone();

    let mut body = col()
        .key(format!("cl-inspector-{}", layer.id))
        .w_full()
        .gap(space::ROW_GAP);

    // Tier 1 upfront: ONLY the 1–2 primary feel controls for this layer kind.
    for ctrl in layer_primary_controls(s, k, theme, layer, w) {
        body = body.child(ctrl);
    }

    // Disclosure 1 — `Blending & Range ▸`: Blend Mode (17), Fill % (Fill-Sensitive), and Blend-If.
    let bif = layer.blend_if_underlying.unwrap_or_default();
    let has_blend_if = !bif.is_full_range();
    let mask_count = layer.masks.len();
    let mut blend_badges: Vec<String> = Vec::new();
    if layer.blend_mode != BlendMode::Normal {
        blend_badges.push(layer.blend_mode.label().to_owned());
    }
    if has_blend_if {
        blend_badges.push("Blend-If".to_owned());
    }
    if mask_count > 0 {
        blend_badges.push(if mask_count == 1 {
            "1 Mask".to_owned()
        } else {
            format!("{mask_count} Masks")
        });
    }
    let blend_active_badge = if blend_badges.is_empty() {
        None
    } else {
        Some(blend_badges.join(" · "))
    };

    body = body.child(layer_disclosure_row(
        theme,
        "studio-layer-blend-disclosure",
        "Blending & Range",
        s.studio.layer_blend_open,
        blend_active_badge,
        Some("Normal".to_owned()),
        |s: &mut AppState| {
            s.studio.layer_blend_open = !s.studio.layer_blend_open;
            if !s.studio.layer_blend_open {
                s.studio.blend_mode_picker_layer_id = None;
            }
            s.bump_inspector_rev();
        },
    ));

    if s.studio.layer_blend_open {
        let picker_open = s
            .studio
            .blend_mode_picker_layer_id
            .as_deref()
            .is_some_and(|id| id == layer.id);
        let lid_bm = lid.clone();
        let bm_pill = row()
            .key(format!("cl-bm-btn-{}", layer.id))
            .role("button")
            .label(format!("Blend mode: {}", layer.blend_mode.label()))
            .help("Choose from all 17 compositing blend modes (Standard & Fill-Sensitive)")
            .cursor(Cursor::Default)
            .focusable(true)
            .press_scale(0.98)
            .w_full()
            .h(size::CAPSULE_SLIDER_H)
            .px(space::LG)
            .items_center()
            .justify_between()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(if picker_open {
                theme.accent_soft
            } else {
                theme.capsule_bg
            })
            .hover(theme.capsule_hover)
            .border(
                border::HAIRLINE,
                if picker_open {
                    theme.accent.alpha(0.45)
                } else {
                    theme.border
                },
            )
            .mark(MARK_CONTROL)
            .child(
                text("Blend Mode")
                    .font(ty::control_label(k))
                    .color(theme.ink_muted),
            )
            .child(
                text(format!("{} ▾", layer.blend_mode.label()))
                    .font(ty::button_compact(k))
                    .color(if picker_open { theme.accent } else { theme.ink }),
            )
            .on_press(move |s: &mut AppState, _tx: &mut rune::Tx| {
                let same = s
                    .studio
                    .blend_mode_picker_layer_id
                    .as_deref()
                    .is_some_and(|id| id == lid_bm);
                s.studio.blend_mode_picker_layer_id =
                    if same { None } else { Some(lid_bm.clone()) };
                s.bump_inspector_rev();
            });

        let mut blend_section = col()
            .key("studio-layer-blend-body")
            .w_full()
            .gap(space::ROW_GAP)
            .child(bm_pill);

        if picker_open {
            blend_section = blend_section.child(blend_mode_picker_panel(
                k,
                theme,
                &layer.id,
                layer.blend_mode,
            ));
        }

        // Fill % appears for the 8 Fill-Sensitive blend modes where Fill diverges from Opacity.
        if layer.blend_mode.is_special_eight() {
            let lid_fill = lid.clone();
            blend_section = blend_section.child(
                StudioSlider::new(
                    format!("cl-fill-{}", layer.id),
                    "Fill",
                    layer.fill_opacity,
                    0.0..=1.0,
                    format!("{:.0}%", layer.fill_opacity * 100.0),
                )
                .reset_val(1.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&lid_fill, done, tx, |l| l.fill_opacity = v);
                })
                .build(theme),
            );
        }

        // Tone Range Blend (Blend-If)
        let (l_sh, l_hi, l_rst) = (lid.clone(), lid.clone(), lid.clone());
        blend_section = blend_section
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        text("Tone Range Blend")
                            .font(ty::group_label(k))
                            .color(theme.ink_faint),
                    )
                    .child(studio_chip(
                        k,
                        theme,
                        "btn-bif-reset",
                        "Full Range",
                        bif.is_full_range(),
                        move |s: &mut AppState, tx| {
                            s.apply_creative_layer_ops_tx(
                                &[CreativeLayerOp::Update {
                                    id: l_rst.clone(),
                                    update: CreativeLayerUpdate {
                                        blend_if_underlying: Some(Some(BlendIfRange::default())),
                                        ..CreativeLayerUpdate::default()
                                    },
                                }],
                                "Reset Tone Range Blend to Full Range",
                                tx,
                            );
                        },
                    )),
            )
            .child(
                StudioSlider::new(
                    "cl-bif-shadow",
                    "Protect Shadows",
                    bif.black_hi,
                    0.0..=0.65,
                    format!("{:.0}%", bif.black_hi * 100.0),
                )
                .reset_val(0.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l_sh, done, tx, |l| {
                        let mut r = l.blend_if_underlying.unwrap_or_default();
                        r.black_lo = (v * 0.35).clamp(0.0, v);
                        r.black_hi = v;
                        l.blend_if_underlying = if r.is_full_range() {
                            None
                        } else {
                            Some(r.sanitized())
                        };
                    });
                })
                .build(theme),
            )
            .child(
                StudioSlider::new(
                    "cl-bif-highlight",
                    "Protect Highlights",
                    1.0 - bif.white_lo,
                    0.0..=0.65,
                    format!("{:.0}%", (1.0 - bif.white_lo) * 100.0),
                )
                .reset_val(0.0)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_creative_layer_slider_tx(&l_hi, done, tx, |l| {
                        let mut r = l.blend_if_underlying.unwrap_or_default();
                        let wlo = (1.0 - v).clamp(r.black_hi, 1.0);
                        r.white_lo = wlo;
                        r.white_hi = (wlo + v * 0.65).clamp(wlo, 1.0);
                        l.blend_if_underlying = if r.is_full_range() {
                            None
                        } else {
                            Some(r.sanitized())
                        };
                    });
                })
                .build(theme),
            );

        body = body.child(blend_section);
    }

    // Disclosure 2 — `Advanced ▸`: ALL remaining expert controls + Reroll Pattern + stage caption.
    let adv_mod = layer_advanced_modified_count(&layer.kind);
    let adv_badge = (adv_mod > 0).then(|| format!("{adv_mod}"));

    body = body.child(layer_disclosure_row(
        theme,
        "studio-layer-advanced-disclosure",
        "Advanced",
        s.studio.layer_advanced_open,
        adv_badge,
        None,
        |s: &mut AppState| {
            s.studio.layer_advanced_open = !s.studio.layer_advanced_open;
            s.bump_inspector_rev();
        },
    ));

    if s.studio.layer_advanced_open {
        let mut adv_col = col()
            .key("studio-layer-advanced-body")
            .w_full()
            .gap(space::ROW_GAP);

        for ctrl in layer_advanced_controls(k, theme, layer, w) {
            adv_col = adv_col.child(ctrl);
        }

        let stage_caption = match layer.stage() {
            CreativeStage::PreTonemapLinear => "HDR Linear",
            CreativeStage::PostTonemapDisplay => "Display",
        };
        let lid_reroll = lid.clone();
        let reroll_btn = row()
            .key(format!("cl-reroll-{}", layer.id))
            .role("button")
            .label("Reroll Pattern")
            .help("Generate a new deterministic grain, texture, dust, or light leak seed for this layer")
            .cursor(Cursor::Default)
            .focusable(true)
            .press_scale(0.97)
            .h(24.0)
            .px(space::SM)
            .center()
            .gap(space::XS)
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .hover(theme.recessed_hover)
            .border(border::HAIRLINE, theme.border)
            .mark(MARK_CONTROL)
            .child(
                icon(&ICON_REROLL_SEED, size::ICON_XS)
                    .color(theme.ink_muted)
                    .a11y_hidden(),
            )
            .child(
                text("Reroll Pattern")
                    .font(ty::button_compact_rest(k))
                    .color(theme.ink_muted),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.apply_creative_layer_ops_tx(
                    &[CreativeLayerOp::RerollSeed {
                        id: Some(lid_reroll.clone()),
                        seed: None,
                    }],
                    "Rerolled Layer Pattern",
                    tx,
                );
            });

        adv_col = adv_col.child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::XS)
                .child(
                    text(stage_caption)
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                )
                .child(reroll_btn),
        );

        body = body.child(adv_col);
    }

    body
}

/// Card 3 — `EFFECT LAYERS` (Collapsed Default in Studio Mode).
pub fn creative_stack_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let layers = &s.recipe.creative_layers;
    let count = layers.len();
    let modified = count > 0;

    let stack_tip = InfoTip {
        title: "Effect Layers",
        shortcut: None,
        description: "Non-destructive analog stack combining HDR Linear optics (Halation, Bloom, Lens Blur, Prism) and Display-stage paper textures, grain, film color grades, and borders.",
        cli_key: "dr fx add / update / reorder  ·  MCP: darkrune_creative_stack",
        tier: "Studio · Layers",
    };

    let add_open = s.studio.add_layer_picker_open;
    let at_cap = count >= MAX_CREATIVE_LAYERS;
    let count_label = if count >= 10 {
        format!("{count}/{MAX_CREATIVE_LAYERS}")
    } else {
        format!("{count}")
    };

    let header_actions = Some(
        row()
            .items_center()
            .gap(space::XS)
            .child(
                StudioBadge::new(count_label)
                    .mono(true)
                    .tone(if modified {
                        StudioBadgeTone::Accent
                    } else {
                        StudioBadgeTone::Neutral
                    })
                    .build(theme),
            )
            .child(
                row()
                    .key("btn-creative-add-layer")
                    .role("button")
                    .label("Add effect layer")
                    .help("Add an optics, paper, grain, film color, or border layer")
                    .expanded(add_open)
                    .cursor(if at_cap {
                        Cursor::NotAllowed
                    } else {
                        Cursor::Default
                    })
                    .focusable(!at_cap)
                    .press_scale(0.97)
                    .h(24.0)
                    .px(space::SM)
                    .center()
                    .gap(space::XS)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .fill(if add_open {
                        theme.accent_soft
                    } else {
                        theme.elevated_bg
                    })
                    .hover(theme.recessed_hover)
                    .border(
                        border::HAIRLINE,
                        if add_open {
                            theme.accent.alpha(0.45)
                        } else {
                            theme.border
                        },
                    )
                    .mark(MARK_PILL)
                    .child(
                        icon(&ICON_PLUS, size::ICON_XS)
                            .color(if add_open { theme.accent } else { theme.ink })
                            .a11y_hidden(),
                    )
                    .child(
                        text("Add ▾")
                            .font(ty::button_compact(k))
                            .color(if add_open { theme.accent } else { theme.ink }),
                    )
                    .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                        if at_cap {
                            return;
                        }
                        if s.appearance.haptics {
                            tx.haptic(Haptic::Selection);
                        }
                        s.studio.creative_stack_open = true;
                        s.studio.quick_tune_open = false;
                        s.studio.add_layer_picker_open = !s.studio.add_layer_picker_open;
                        s.bump_inspector_rev();
                    }),
            ),
    );

    let mut content = col().w_full().gap(space::ROW_GAP);

    if add_open {
        content = content.child(add_layer_picker_panel(k, theme));
    }

    if layers.is_empty() {
        let quick_row = row()
            .w_full()
            .gap(space::XS)
            .flex_wrap()
            .child(studio_chip(
                k,
                theme,
                "btn-quick-add-halation",
                "+ Halation",
                false,
                |s, tx| {
                    let before_len = s.recipe.creative_layers.len();
                    s.apply_creative_layer_ops_tx(
                        &[CreativeLayerOp::Add {
                            layer: default_halation_layer(),
                            index: None,
                        }],
                        "Added Halation",
                        tx,
                    );
                    if s.recipe.creative_layers.len() > before_len
                        && let Some(added) = s.recipe.creative_layers.last()
                    {
                        s.studio.selected_creative_layer_id = Some(added.id.clone());
                        s.bump_inspector_rev();
                    }
                },
            ))
            .child(studio_chip(
                k,
                theme,
                "btn-quick-add-texture",
                "+ Paper & Texture",
                false,
                |s, tx| {
                    let before_len = s.recipe.creative_layers.len();
                    s.apply_creative_layer_ops_tx(
                        &[CreativeLayerOp::Add {
                            layer: default_texture_stack_layer(),
                            index: None,
                        }],
                        "Added Paper & Texture",
                        tx,
                    );
                    if s.recipe.creative_layers.len() > before_len
                        && let Some(added) = s.recipe.creative_layers.last()
                    {
                        s.studio.selected_creative_layer_id = Some(added.id.clone());
                        s.bump_inspector_rev();
                    }
                },
            ))
            .child(studio_chip(
                k,
                theme,
                "btn-quick-add-lut",
                "+ Film Color",
                false,
                |s, tx| {
                    let before_len = s.recipe.creative_layers.len();
                    s.apply_creative_layer_ops_tx(
                        &[CreativeLayerOp::Add {
                            layer: default_film_lut_layer(),
                            index: None,
                        }],
                        "Added Film Color Grade",
                        tx,
                    );
                    if s.recipe.creative_layers.len() > before_len
                        && let Some(added) = s.recipe.creative_layers.last()
                    {
                        s.studio.selected_creative_layer_id = Some(added.id.clone());
                        s.bump_inspector_rev();
                    }
                },
            ));

        content = content
            .child(
                text(
                    "No effect layers active. Pick a Look above or start stacking optics & paper.",
                )
                .font(ty::caption(k))
                .color(theme.ink_faint)
                .wrap(),
            )
            .child(quick_row);
    } else {
        let sel_idx = selected_creative_layer_index(s);
        let mut list = col()
            .key("studio-creative-layer-list")
            .w_full()
            .gap(space::XS);
        for (idx, layer) in layers.iter().enumerate() {
            let is_sel = sel_idx == Some(idx);
            list = list.child(render_layer_row(s, k, theme, idx, count, layer, is_sel));
        }
        content = content.child(list);
    }

    collapsible_studio_card(
        theme,
        "card-creative-stack",
        "Effect Layers",
        s.studio.creative_stack_open,
        modified,
        |s: &mut AppState| {
            let next = !s.studio.creative_stack_open;
            s.studio.creative_stack_open = next;
            if next {
                s.studio.quick_tune_open = false;
            }
            s.bump_inspector_rev();
        },
        Some(info_badge(
            k,
            stack_tip,
            s.hovered_info.is_some_and(|h| h.title == stack_tip.title),
        )),
        header_actions,
        content,
    )
}
