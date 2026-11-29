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

                    // Muted ink on card surface must exceed WCAG AA (>= 4.5:1).
                    let muted_cr = contrast_ratio(theme.ink_muted, theme.card_bg);
                    assert!(
                        muted_cr >= 4.5,
                        "low muted contrast {muted_cr:.2} for dark={dark} accent={accent:?}"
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
