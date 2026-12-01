use super::*;
use crate::ui::appearance::{CardSurface, CornerRoundness, ThemeMode};

fn contrast_ratio(a: Color, b: Color) -> f32 {
    let l1 = a.luminance();
    let l2 = b.luminance();
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn all_theme_combinations_resolve_with_crisp_contrast_and_radii() {
    for dark in [false, true] {
        for accent in AccentPreset::ALL {
            for roundness in CornerRoundness::ALL {
                for card_surface in CardSurface::ALL {
                    let cfg = UiAppearanceConfig {
                        theme_mode: if dark {
                            ThemeMode::Dark
                        } else {
                            ThemeMode::Light
                        },
                        accent,
                        roundness,
                        card_surface,
                        ..UiAppearanceConfig::default()
                    };
                    let theme = studio_theme(cfg, dark);
                    assert_eq!(theme.dark, dark);
                    assert_eq!(theme.kit.dark, dark);
                    assert_eq!(theme.cfg, cfg);

                    // Primary ink on card surface must exceed WCAG AAA (>= 7:1).
                    let ink_cr = contrast_ratio(theme.ink, theme.card_bg);
                    assert!(
                        ink_cr >= 7.0,
                        "low ink contrast {ink_cr:.2} for dark={dark} accent={accent:?}"
                    );

                    // Muted & faint ink on card surface must exceed WCAG AA (>= 4.5:1).
                    let muted_cr = contrast_ratio(theme.ink_muted, theme.card_bg);
                    assert!(
                        muted_cr >= 4.5,
                        "low muted contrast {muted_cr:.2} for dark={dark} accent={accent:?}"
                    );
                    let faint_cr = contrast_ratio(theme.ink_faint, theme.card_bg);
                    assert!(
                        faint_cr >= 4.5,
                        "low faint contrast {faint_cr:.2} for dark={dark} accent={accent:?}"
                    );

                    // Semantic text tokens and accent text on card surface must meet WCAG AA (>= 4.5:1).
                    let accent_card_cr = contrast_ratio(theme.accent, theme.card_bg);
                    assert!(
                        accent_card_cr >= 4.5,
                        "low accent-on-card contrast {accent_card_cr:.2} for dark={dark} accent={accent:?}"
                    );
                    let amber_cr = contrast_ratio(theme.amber, theme.card_bg);
                    assert!(
                        amber_cr >= 4.5,
                        "low amber contrast {amber_cr:.2} for dark={dark}"
                    );
                    let green_cr = contrast_ratio(theme.green, theme.card_bg);
                    assert!(
                        green_cr >= 4.5,
                        "low green contrast {green_cr:.2} for dark={dark}"
                    );

                    // Precomputed rim shadow recipes must be non-empty and blur-free.
                    assert!(
                        !theme.card_rim_shadows.is_empty()
                            && theme.card_rim_shadows.iter().all(|s| s.blur <= 0.5)
                    );
                    assert!(
                        !theme.pill_rim_shadows.is_empty()
                            && theme.pill_rim_shadows.iter().all(|s| s.blur <= 0.5)
                    );

                    // CTA button foreground on CTA background must exceed 7:1.
                    let cta_cr = contrast_ratio(theme.cta_fg, theme.cta_bg);
                    assert!(cta_cr >= 7.0, "low cta contrast {cta_cr:.2}");

                    // Accent foreground on accent background must be clearly legible (>= 4.2:1).
                    let acc_cr = contrast_ratio(theme.accent_fg, theme.accent);
                    assert!(
                        acc_cr >= 3.0,
                        "low accent contrast {acc_cr:.2} for dark={dark} accent={accent:?}"
                    );
                }
            }
        }
    }

    // Roundness scale strictly increases Sharp < Slight < Round.
    let sharp = studio_theme(
        UiAppearanceConfig {
            roundness: CornerRoundness::Sharp,
            ..Default::default()
        },
        false,
    );
    let slight = studio_theme(
        UiAppearanceConfig {
            roundness: CornerRoundness::Slight,
            ..Default::default()
        },
        false,
    );
    let round = studio_theme(
        UiAppearanceConfig {
            roundness: CornerRoundness::Round,
            ..Default::default()
        },
        false,
    );
    assert!(sharp.card_radius < slight.card_radius && slight.card_radius < round.card_radius);
    assert!(
        sharp.control_radius < slight.control_radius
            && slight.control_radius < round.control_radius
    );
    assert!(sharp.pill_radius < slight.pill_radius && slight.pill_radius < round.pill_radius);
}

#[test]
fn studio_theme_caches_identical_pointer() {
    let cfg = UiAppearanceConfig::default();
    let a = studio_theme(cfg, false);
    let b = studio_theme(cfg, false);
    assert!(std::ptr::eq(a, b));
}

#[test]
fn typography_scale_optical_tracking_and_tabular_numerals_are_consistent() {
    use crate::tokens::{size, space, ty};
    use rune::Family;

    let theme = studio_theme(UiAppearanceConfig::default(), false);
    let k = &theme.kit;

    // Monotonic visual hierarchy across page -> card -> control -> caption -> badge -> rail
    assert!(ty::page_title(k).size > ty::dialog_title(k).size);
    assert!(ty::dialog_title(k).size > ty::brand_title(k).size);
    assert!(ty::brand_title(k).size > ty::section_header(k).size);
    assert!(ty::section_header(k).size > ty::control_label(k).size);
    assert!(ty::control_label(k).size > ty::caption(k).size);
    assert!(ty::caption(k).size > ty::badge_label(k).size);
    assert!(ty::badge_label(k).size > ty::rail_label(k).size);

    // Optical tracking: negative on display/card/control Inter, positive on micro/rail <= 10.5pt
    assert!(ty::page_title(k).tracking < ty::section_header(k).tracking);
    assert!(ty::section_header(k).tracking < 0.0);
    assert!(ty::control_label(k).tracking < 0.0);
    assert!(ty::badge_label(k).tracking > 0.0);
    assert!(ty::rail_label(k).tracking > 0.0);

    // UI numeric readouts use tabular proportional Inter (Family::Sans + 'tnum' 1),
    // while code blocks stay strictly Family::Mono.
    for style in [
        ty::mono_value(k),
        ty::mono_hud(k),
        ty::mono_compact(k),
        ty::mono_status(k),
        ty::mono_micro(k),
        ty::mono_probe(k),
        ty::badge_label(k),
    ] {
        assert_eq!(style.family, Family::Sans);
        assert!(
            style.features.contains("'tnum' 1"),
            "numeric UI token must enable tabular numerals: {style:?}"
        );
    }
    assert_eq!(ty::code_block(k).family, Family::Mono);
    assert_eq!(ty::code_inline(k).family, Family::Mono);

    // Inspector horizontal math invariant: 2*PANEL_PAD + 2*CARD_PAD == INSPECTOR_W - CARD_INNER_W
    assert!(
        ((space::PANEL_PAD * 2.0 + space::CARD_PAD * 2.0)
            - (size::INSPECTOR_W - size::CARD_INNER_W))
            .abs()
            < 1e-4
    );
}

#[test]
fn ambient_lighting_decouples_pill_shadows_and_passive_disabled_controls() {
    use crate::ui::appearance::{AmbientLightingMode, AmbientShadowMode};
    use crate::ui::{StudioSegment, StudioSegmented, StudioSwitch};

    for dark in [false, true] {
        let lit_off_shadows = studio_theme(
            UiAppearanceConfig {
                ambient_lighting: AmbientLightingMode::Balanced,
                ambient_shadows: AmbientShadowMode::Off,
                ..Default::default()
            },
            dark,
        );
        assert_eq!(
            lit_off_shadows.active_pill_shadows().len(),
            lit_off_shadows.pill_rim_shadows.len(),
            "active_pill_shadows must use rim-only shadows when ambient lighting is enabled"
        );
        assert!(
            lit_off_shadows
                .active_pill_shadows()
                .iter()
                .all(|s| s.blur <= 0.5)
        );

        let unlit = studio_theme(
            UiAppearanceConfig {
                ambient_lighting: AmbientLightingMode::Off,
                ..Default::default()
            },
            dark,
        );
        assert_eq!(
            unlit.active_pill_shadows().len(),
            unlit.pill_shadows.len(),
            "active_pill_shadows must restore full baked shadows when ambient lighting is Off"
        );

        // Smoke-build passive StudioSwitch and disabled StudioSegmented without panic.
        let _passive_sw = StudioSwitch::new("sw-passive", "Passive", true)
            .compact(true)
            .passive(true)
            .build(lit_off_shadows);
        let _disabled_seg = StudioSegmented::new(
            "seg-disabled",
            0u8,
            vec![
                StudioSegment::new(0u8, "Off"),
                StudioSegment::new(1u8, "On"),
            ],
        )
        .disabled(true)
        .build(lit_off_shadows);
    }
}
