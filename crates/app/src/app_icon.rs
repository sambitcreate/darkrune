//! Darkrune V11 Grainy Cropped-D app icons, live macOS Dock icon switcher, and Settings picker.
//!
//! Embeds all 7 approved V11 color-theory palettes (exported at native `1024×1024` from Figma):
//! - `assets/icons/ui/<slug>.png` (`128×128` full-bleed) for crisp 2× Retina in-app rendering
//!   (Titlebar brand mark, Settings → Appearance picker, and About dialog).
//! - `assets/icons/dock/<slug>.png` (`256×256` macOS HIG superellipse + drop shadow) for instant
//!   live macOS Dock icon switching via `NSApplication::setApplicationIconImage`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use rune::{El, Pixels, col, el, row, text};

use crate::settings_view::{active_option_border, settings_card};
use crate::state::{AppState, InfoTip};
use crate::tokens::{border, radius, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{CardSurface, StudioBadge, StudioBadgeTone, StudioTheme};
use crate::widgets::info_badge;

/// User-selectable Darkrune V11 studio app icon palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AppIconVariant {
    /// V11-01 · Japanese Cobalt (`#2548A8`) & Ochre Gold (`#DFA51E`) — Default bundle icon.
    #[default]
    CobaltOchre = 0,
    /// V11-03 · Darkroom Carmine (`#AD211A`) & Pale Sulfur (`#ECD874`).
    CarmineSulfur = 1,
    /// V11-04 · Pine Viridian (`#19573E`) & Persimmon Coral (`#EB6A3A`).
    ViridianPersimmon = 2,
    /// V11-05 · Aubergine Noir (`#36184F`) & Citron Lime (`#CBE03B`).
    AubergineCitron = 3,
    /// V11-06 · Prussian Ink (`#154059`) & Sunlit Apricot (`#F09B66`).
    PrussianApricot = 4,
    /// V11-07 · Burnt Sienna (`#612A17`) & Cerulean Mist (`#60AFF2`).
    SiennaCerulean = 5,
    /// V11-08 · Silver-Gelatin Charcoal (`#1C1E24`) & Kodak Amber (`#E5A222`).
    CharcoalAmber = 6,
}

impl AppIconVariant {
    pub const ALL: [Self; 7] = [
        Self::CobaltOchre,
        Self::CarmineSulfur,
        Self::ViridianPersimmon,
        Self::AubergineCitron,
        Self::PrussianApricot,
        Self::SiennaCerulean,
        Self::CharcoalAmber,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::CobaltOchre => "cobalt_ochre",
            Self::CarmineSulfur => "carmine_sulfur",
            Self::ViridianPersimmon => "viridian_persimmon",
            Self::AubergineCitron => "aubergine_citron",
            Self::PrussianApricot => "prussian_apricot",
            Self::SiennaCerulean => "sienna_cerulean",
            Self::CharcoalAmber => "charcoal_amber",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "cobalt_ochre" | "cobalt" | "default" | "v11_01" => Some(Self::CobaltOchre),
            "carmine_sulfur" | "carmine" | "crimson" | "v11_03" => Some(Self::CarmineSulfur),
            "viridian_persimmon" | "viridian" | "green" | "v11_04" => Some(Self::ViridianPersimmon),
            "aubergine_citron" | "aubergine" | "plum" | "v11_05" => Some(Self::AubergineCitron),
            "prussian_apricot" | "prussian" | "teal" | "v11_06" => Some(Self::PrussianApricot),
            "sienna_cerulean" | "sienna" | "umber" | "v11_07" => Some(Self::SiennaCerulean),
            "charcoal_amber" | "charcoal" | "obsidian" | "v11_08" => Some(Self::CharcoalAmber),
            _ => None,
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::CobaltOchre => "Cobalt",
            Self::CarmineSulfur => "Carmine",
            Self::ViridianPersimmon => "Viridian",
            Self::AubergineCitron => "Aubergine",
            Self::PrussianApricot => "Prussian",
            Self::SiennaCerulean => "Sienna",
            Self::CharcoalAmber => "Charcoal",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CobaltOchre => "Cobalt & Ochre",
            Self::CarmineSulfur => "Carmine & Sulfur",
            Self::ViridianPersimmon => "Viridian & Persimmon",
            Self::AubergineCitron => "Aubergine & Citron",
            Self::PrussianApricot => "Prussian & Apricot",
            Self::SiennaCerulean => "Sienna & Cerulean",
            Self::CharcoalAmber => "Charcoal & Amber",
        }
    }

    pub const fn ui_png_bytes(self) -> &'static [u8] {
        match self {
            Self::CobaltOchre => include_bytes!("../../../assets/icons/ui/cobalt-ochre.png"),
            Self::CarmineSulfur => include_bytes!("../../../assets/icons/ui/carmine-sulfur.png"),
            Self::ViridianPersimmon => {
                include_bytes!("../../../assets/icons/ui/viridian-persimmon.png")
            }
            Self::AubergineCitron => {
                include_bytes!("../../../assets/icons/ui/aubergine-citron.png")
            }
            Self::PrussianApricot => {
                include_bytes!("../../../assets/icons/ui/prussian-apricot.png")
            }
            Self::SiennaCerulean => include_bytes!("../../../assets/icons/ui/sienna-cerulean.png"),
            Self::CharcoalAmber => include_bytes!("../../../assets/icons/ui/charcoal-amber.png"),
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub const fn dock_png_bytes(self) -> &'static [u8] {
        match self {
            Self::CobaltOchre => include_bytes!("../../../assets/icons/dock/cobalt-ochre.png"),
            Self::CarmineSulfur => include_bytes!("../../../assets/icons/dock/carmine-sulfur.png"),
            Self::ViridianPersimmon => {
                include_bytes!("../../../assets/icons/dock/viridian-persimmon.png")
            }
            Self::AubergineCitron => {
                include_bytes!("../../../assets/icons/dock/aubergine-citron.png")
            }
            Self::PrussianApricot => {
                include_bytes!("../../../assets/icons/dock/prussian-apricot.png")
            }
            Self::SiennaCerulean => {
                include_bytes!("../../../assets/icons/dock/sienna-cerulean.png")
            }
            Self::CharcoalAmber => include_bytes!("../../../assets/icons/dock/charcoal-amber.png"),
        }
    }
}

/// Returns a lazily-decoded `128×128` RGBA8 `Pixels` texture for `variant`.
pub fn ui_pixels(variant: AppIconVariant) -> &'static Pixels {
    static CACHE: [OnceLock<Pixels>; 7] = [const { OnceLock::new() }; 7];
    CACHE[variant.index()].get_or_init(|| {
        let px = Pixels::new();
        if let Ok(img) =
            image::load_from_memory_with_format(variant.ui_png_bytes(), image::ImageFormat::Png)
        {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            px.set(w, h, rgba.into_raw());
        }
        px
    })
}

static LAST_APPLIED_DOCK_ICON: AtomicU8 = AtomicU8::new(u8::MAX);

/// Ensures the live macOS Dock icon matches `variant` (cheap atomic no-op once synced,
/// and automatically skipped during unit tests or headless `--snap` rendering).
pub fn sync_dock_icon_if_needed(variant: AppIconVariant) {
    if cfg!(test) || rune::tooling::is_headless() {
        return;
    }
    let idx = variant as u8;
    if LAST_APPLIED_DOCK_ICON.load(Ordering::Relaxed) == idx {
        return;
    }
    if apply_macos_dock_icon(variant) {
        LAST_APPLIED_DOCK_ICON.store(idx, Ordering::Relaxed);
    }
}

/// Applies `variant`'s macOS HIG squircle icon to the running `NSApplication` Dock tile.
#[cfg(target_os = "macos")]
pub fn apply_macos_dock_icon(variant: AppIconVariant) -> bool {
    if cfg!(test) || rune::tooling::is_headless() {
        return false;
    }
    use objc2::AnyThread;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let data = NSData::with_bytes(variant.dock_png_bytes());
    let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: `mtm` proves we are on the AppKit main thread and `img` is a valid `NSImage`.
    unsafe {
        app.setApplicationIconImage(Some(&img));
    }
    true
}

#[cfg(not(target_os = "macos"))]
pub fn apply_macos_dock_icon(_variant: AppIconVariant) -> bool {
    false
}

/// Crisp continuous-squircle Darkrune brand icon element (`size × size` pt).
pub fn brand_icon_el(variant: AppIconVariant, size: f32) -> El {
    let r = radius::squircle(size);
    el().size(size, size)
        .radius(r)
        .continuous_corners()
        .pixels(ui_pixels(variant))
        .mark(MARK_FLAT)
        .a11y_hidden()
}

/// Settings → Appearance & UI card allowing 1-click selection across all 7 V11 studio icons.
pub(crate) fn app_icon_card(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let tip = InfoTip {
        title: "App Icon",
        shortcut: None,
        description: "Choose from 7 grainy print-minimalist Darkrune icons. Updates the live macOS Dock tile, titlebar mark, and About dialog immediately.",
        cli_key: "settings.json → appearance.app_icon",
        tier: "Settings · Appearance",
    };

    let mut tiles = row()
        .key("settings-app-icon-group")
        .role("radiogroup")
        .label("App icon")
        .w_full()
        .gap(space::ROW_GAP);

    for variant in AppIconVariant::ALL {
        let active = s.appearance.app_icon == variant;
        let base = col()
            .key(format!("settings-app-icon-{}", variant.slug()))
            .role("radio")
            .label(variant.label())
            .checked(active)
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .py(space::LG)
            .px(space::XS)
            .gap(space::SM)
            .items_center()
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
            .help(variant.label())
            .child(brand_icon_el(variant, 44.0))
            .child(
                text(variant.short_label())
                    .font(if active {
                        ty::badge_label(k)
                    } else {
                        ty::rail_label(k)
                    })
                    .color(if active { theme.ink } else { theme.ink_muted }),
            )
            .on_press_tx(move |s: &mut AppState, tx| s.set_app_icon_tx(variant, tx));

        let (stroke_w, stroke_col) = if active {
            active_option_border(theme)
        } else if theme.cfg.card_surface == CardSurface::Outline {
            (border::HAIRLINE, theme.border_strong)
        } else {
            (border::HAIRLINE, theme.divider)
        };
        let tile = base.border(stroke_w, stroke_col);
        tiles = tiles.child(tile);
    }

    settings_card(theme, "settings-appearance-app-icon")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            text("App Icon")
                                .font(ty::section_header(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            tip,
                            s.hovered_info.is_some_and(|h| h.title == tip.title),
                        )),
                )
                .child(
                    StudioBadge::new(s.appearance.app_icon.label())
                        .tone(StudioBadgeTone::Neutral)
                        .build(theme),
                ),
        )
        .child(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_seven_embedded_app_icons_decode_cleanly() {
        for variant in AppIconVariant::ALL {
            assert_eq!(AppIconVariant::from_slug(variant.slug()), Some(variant));
            let ui_img = image::load_from_memory_with_format(
                variant.ui_png_bytes(),
                image::ImageFormat::Png,
            )
            .expect("valid embedded UI icon PNG");
            assert_eq!(ui_img.width(), 128);
            assert_eq!(ui_img.height(), 128);

            let dock_img = image::load_from_memory_with_format(
                variant.dock_png_bytes(),
                image::ImageFormat::Png,
            )
            .expect("valid embedded Dock icon PNG");
            assert_eq!(dock_img.width(), 256);
            assert_eq!(dock_img.height(), 256);
        }
    }
}
