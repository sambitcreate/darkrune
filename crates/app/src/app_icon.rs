//! Darkrune V11 Grainy Cropped-D app icons, live macOS Dock icon switcher, and Settings picker.
//!
//! Embeds all 7 approved V11 color-theory palettes (exported at native `1024×1024` from Figma):
//! - `assets/icons/ui/<slug>.png` (`128×128` full-bleed) for crisp 2× Retina in-app rendering
//!   (Titlebar brand mark, Settings → Appearance picker, and About dialog).
//! - `assets/icons/dock/<slug>.png` (`256×256` macOS HIG superellipse + drop shadow) for instant
//!   live macOS Dock icon switching via `NSApplication::setApplicationIconImage`.

use std::sync::OnceLock;
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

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
#[cfg(target_os = "macos")]
static LAUNCH_FINISHED: AtomicBool = AtomicBool::new(false);

/// Returns `true` once macOS AppKit has completed `applicationDidFinishLaunching:`.
///
/// Rune builds the first window before launch finishes (`with_init_before_finish_launching(true)`),
/// so calling `setApplicationIconImage:` before this flips to `true` gets overwritten by AppKit
/// painting the bundle's static `AppIcon.icns`.
#[cfg(target_os = "macos")]
fn is_finished_launching() -> bool {
    if LAUNCH_FINISHED.load(Ordering::Relaxed) {
        return true;
    }
    let done = objc2_app_kit::NSRunningApplication::currentApplication().isFinishedLaunching();
    if done {
        LAUNCH_FINISHED.store(true, Ordering::Release);
    }
    done
}

/// Builds a concrete 2× Retina `NSImage` sized to `logical_size` (`128×128 pt` by default) from
/// `variant`'s `256×256` RGBA Dock PNG so AppKit never relies on a faulting `CGImageSource` or
/// double-upscales a `256×256 pt` image.
#[cfg(target_os = "macos")]
fn build_macos_dock_image(
    variant: AppIconVariant,
    logical_size: objc2_foundation::NSSize,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSImage>> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSData, NSSize};

    let size = if logical_size.width > 0.0 && logical_size.height > 0.0 {
        logical_size
    } else {
        NSSize::new(128.0, 128.0)
    };
    let data = NSData::with_bytes(variant.dock_png_bytes());
    let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &data)?;
    rep.setSize(size);
    let img = NSImage::initWithSize(NSImage::alloc(), size);
    img.addRepresentation(&rep);
    Some(img)
}

/// Ensures the live OS app / macOS Dock icon matches `variant`.
///
/// Returns `true` once synced (or when intentionally skipped in unit tests / headless `--snap`),
/// or `false` if AppKit has not yet finished launching so `poll_app` can retry shortly after.
pub fn sync_dock_icon_if_needed(variant: AppIconVariant) -> bool {
    if cfg!(test) || rune::tooling::is_headless() {
        return true;
    }
    let idx = variant as u8;
    if LAST_APPLIED_DOCK_ICON.load(Ordering::Relaxed) == idx {
        return true;
    }
    if apply_os_app_icon(variant) {
        LAST_APPLIED_DOCK_ICON.store(idx, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// Spaces out and limits attempts to set the Dock icon, however often the UI loop asks.
#[derive(Debug, Default)]
pub struct DockIconRetry {
    failures: u8,
    next: Option<Instant>,
}

impl DockIconRetry {
    /// Tries `apply` if an attempt is due. Returns how long to wait before the next one, or `None`
    /// when there is nothing left to do: it worked, or it failed 8 times over about 5 seconds, so
    /// an icon AppKit refuses can't wake the app forever.
    pub fn attempt(&mut self, now: Instant, apply: impl FnOnce() -> bool) -> Option<Duration> {
        if self.failures > 0 {
            let wait = self.next?.saturating_duration_since(now);
            if !wait.is_zero() {
                return Some(wait);
            }
        }
        if apply() {
            *self = Self::default();
            return None;
        }
        self.failures += 1;
        let delay = (self.failures < 8).then(|| Duration::from_millis(40 << (self.failures - 1)));
        self.next = delay.map(|d| now + d);
        delay
    }
}

static DOCK_ICON_RETRY: std::sync::Mutex<DockIconRetry> = std::sync::Mutex::new(DockIconRetry {
    failures: 0,
    next: None,
});

/// Lets a new icon choice try again after earlier attempts gave up.
pub fn reset_dock_icon_retries() {
    if let Ok(mut retry) = DOCK_ICON_RETRY.lock() {
        *retry = DockIconRetry::default();
    }
}

/// [`sync_dock_icon_if_needed`] for the UI loop: wakes `tx` for another try while one is worth it.
pub fn sync_dock_icon_or_retry(variant: AppIconVariant, tx: &mut rune::Tx) {
    if cfg!(test)
        || rune::tooling::is_headless()
        || LAST_APPLIED_DOCK_ICON.load(Ordering::Relaxed) == variant as u8
    {
        return;
    }
    let wait = DOCK_ICON_RETRY
        .lock()
        .ok()
        .and_then(|mut r| r.attempt(Instant::now(), || sync_dock_icon_if_needed(variant)));
    if let Some(wait) = wait {
        tx.wake_after_key(crate::power::WAKE_DOCK_ICON, wait);
    }
}

/// Flushes the live macOS `NSDockTile` after window focus transitions so macOS Tahoe's Dock
/// compositor never leaves a stale snapshot after background/foreground or power transitions.
#[cfg(target_os = "macos")]
pub fn refresh_dock_tile_display() {
    if cfg!(test)
        || rune::tooling::is_headless()
        || LAST_APPLIED_DOCK_ICON.load(Ordering::Relaxed) == u8::MAX
        || !is_finished_launching()
    {
        return;
    }
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    objc2::rc::autoreleasepool(|_| {
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let tile = app.dockTile();
        if let Some(cv) = tile.contentView(mtm) {
            cv.setNeedsDisplay(true);
        }
        tile.display();
    });
}

#[cfg(not(target_os = "macos"))]
pub fn refresh_dock_tile_display() {}

/// Applies `variant`'s macOS HIG squircle icon to the running `NSApplication` Dock tile and
/// `⌘Tab` switcher.
///
/// On macOS 26/27 (Tahoe), repeated `setApplicationIconImage:` calls reuse the same internal
/// `NSImageView` and `NSImage*` wrapper on `dockTile.contentView` with `needsDisplay == false`.
/// Resetting via `setApplicationIconImage(None)` first, assigning a concrete 2× Retina
/// `NSBitmapImageRep`-backed `NSImage` matched to `dockTile.size()`, marking the tile's
/// `contentView` dirty, and flushing `dockTile.display()` ensures reliable live updates.
#[cfg(target_os = "macos")]
pub fn apply_os_app_icon(variant: AppIconVariant) -> bool {
    if cfg!(test) || rune::tooling::is_headless() {
        return false;
    }
    if !is_finished_launching() {
        return false;
    }
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return false;
    };
    objc2::rc::autoreleasepool(|_| {
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let tile = app.dockTile();
        let Some(img) = build_macos_dock_image(variant, tile.size()) else {
            return false;
        };
        // SAFETY: `mtm` proves we are on the AppKit main thread after `applicationDidFinishLaunching:`
        // and `img` is a valid concrete `NSImage`.
        unsafe {
            // Clear the previous AppKit-managed `NSDockTile` `NSImageView` wrapper first so macOS
            // Tahoe never skips invalidation when swapping between custom icons in-place.
            app.setApplicationIconImage(None);
            app.setApplicationIconImage(Some(&img));
        }
        if let Some(cv) = tile.contentView(mtm) {
            cv.setNeedsDisplay(true);
        }
        tile.display();
        true
    })
}

#[cfg(not(target_os = "macos"))]
pub fn apply_os_app_icon(variant: AppIconVariant) -> bool {
    if cfg!(test) || rune::tooling::is_headless() {
        return false;
    }
    rune::set_app_icon(variant.dock_png_bytes().to_vec()).is_ok()
}

/// Crisp continuous-squircle Darkrune brand icon element (`size × size` pt).
pub fn brand_icon_el(variant: AppIconVariant, size: f32) -> El {
    let r = radius::squircle(size);
    el().key(format!("brand-icon-{}", variant.slug()))
        .size(size, size)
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
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| s.set_app_icon_tx(variant, tx));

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

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_dock_icon_builds_concrete_retina_bitmap_rep() {
        use objc2_foundation::NSSize;

        for variant in AppIconVariant::ALL {
            let img = build_macos_dock_image(variant, NSSize::new(128.0, 128.0))
                .expect("builds concrete NSImage");
            let sz = img.size();
            assert_eq!(sz.width, 128.0);
            assert_eq!(sz.height, 128.0);

            // Zero tile size falls back cleanly to 128×128 pt.
            let fallback = build_macos_dock_image(variant, NSSize::new(0.0, 0.0))
                .expect("builds fallback NSImage");
            assert_eq!(fallback.size().width, 128.0);
            assert_eq!(fallback.size().height, 128.0);
        }
    }
}
