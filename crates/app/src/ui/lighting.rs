//! Compositor lighting marks, surface material taxonomy, and `rune-light` primitive mapping.
//!
//! Bit layout for `El::mark(u32)` values (matching Rune's `cursed-settings` / `lab` conventions):
//! - Bit 31 (`0x8000_0000`): always set for explicit marks (`0` inherits from parent).
//! - Bits 24..27: [`LightRole`] (`Chrome = 0`, `Overlay = 1`, `ViewportHud = 2`, `PhotoSlot = 3`).
//! - Bits 16..23: [`LightMaterial`] (`Flat = 0`, `Card = 1`, `Pill = 2`, `Control = 3`,
//!   `RailTile = 4`, `Thumb = 5`).

use rune::color::srgb_decode;
use rune::render::{Instance, NO_CLIP};
use rune_editor_core::{DevelopRecipe, ViewportCamera};
use rune_light::{Gi, Prim, Settings, TextPolicy};

use crate::ui::appearance::AmbientLightingMode;

const EXPLICIT_BIT: u32 = 1 << 31;

/// High-level compositor layer routing for marked element subtrees.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightRole {
    /// Lit UI chrome (toolbar, inspector, filmstrip, status bar, canvas surround).
    Chrome = 0,
    /// Top-level floating overlays (popovers, toasts, command palette, modals).
    /// Drawn untouched above the lit frame so `backdrop_blur` and enter/exit transitions work cleanly.
    Overlay = 1,
    /// Floating HUD pills, vector guides, and pinned markers anchored over the photo viewport.
    ViewportHud = 2,
    /// The central GPU photo viewport effect slot.
    PhotoSlot = 3,
}

/// Physical surface material profile used by `rune-light` for bevel normals, GGX gloss,
/// contact AO, and sphere-traced soft shadow casting.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightMaterial {
    /// Flat on the UI plane (receives light & shadows, casts none).
    Flat = 0,
    /// Floating studio card container (inspector cards, histogram, collapsible sections).
    Card = 1,
    /// Elevated toolbar pill, primary CTA, or active segmented selection thumb.
    Pill = 2,
    /// Interactive tactile control sitting on top of a card (capsule slider, switch, scrub pill).
    Control = 3,
    /// Active tile inside the vertical right-edge icon rail.
    RailTile = 4,
    /// Filmstrip photo thumbnail card.
    Thumb = 5,
}

/// Encodes a non-zero `El::mark(u32)` value combining role and lighting material.
#[inline]
pub const fn light_mark(role: LightRole, material: LightMaterial) -> u32 {
    EXPLICIT_BIT | ((role as u32) << 24) | ((material as u32) << 16)
}

pub const MARK_FLAT: u32 = light_mark(LightRole::Chrome, LightMaterial::Flat);
pub const MARK_CARD: u32 = light_mark(LightRole::Chrome, LightMaterial::Card);
pub const MARK_PILL: u32 = light_mark(LightRole::Chrome, LightMaterial::Pill);
pub const MARK_CONTROL: u32 = light_mark(LightRole::Chrome, LightMaterial::Control);
pub const MARK_RAIL_TILE: u32 = light_mark(LightRole::Chrome, LightMaterial::RailTile);
pub const MARK_THUMB: u32 = light_mark(LightRole::Chrome, LightMaterial::Thumb);
pub const MARK_OVERLAY: u32 = light_mark(LightRole::Overlay, LightMaterial::Flat);
pub const MARK_VIEWPORT_HUD: u32 = light_mark(LightRole::ViewportHud, LightMaterial::Flat);
pub const MARK_PHOTO_SLOT: u32 = light_mark(LightRole::PhotoSlot, LightMaterial::Flat);

#[inline]
pub const fn mark_role(m: u32) -> LightRole {
    if (m & EXPLICIT_BIT) == 0 {
        return LightRole::Chrome;
    }
    match ((m >> 24) & 0x0F) as u8 {
        1 => LightRole::Overlay,
        2 => LightRole::ViewportHud,
        3 => LightRole::PhotoSlot,
        _ => LightRole::Chrome,
    }
}

#[inline]
pub const fn mark_material(m: u32) -> LightMaterial {
    if (m & EXPLICIT_BIT) == 0 {
        return LightMaterial::Flat;
    }
    match ((m >> 16) & 0xFF) as u8 {
        1 => LightMaterial::Card,
        2 => LightMaterial::Pill,
        3 => LightMaterial::Control,
        4 => LightMaterial::RailTile,
        5 => LightMaterial::Thumb,
        _ => LightMaterial::Flat,
    }
}

/// Computes the exact device-pixel `[x, y, w, h]` rectangle of the fitted photograph inside
/// `slot_rect`, matching `fs_main` in `shaders/develop.wgsl` (`pad = 28.0` px, oriented/cropped
/// aspect ratio, `camera.zoom`, `camera.pan`), clamped to `slot_rect`.
pub fn compute_photo_frame_rect(
    slot_rect: [f32; 4],
    image_size: [u32; 2],
    recipe: &DevelopRecipe,
    camera: &ViewportCamera,
) -> [f32; 4] {
    let slot_w = slot_rect[2].max(1.0);
    let slot_h = slot_rect[3].max(1.0);
    let [ori_w, ori_h] = recipe
        .geometry
        .oriented_size(image_size[0].max(1), image_size[1].max(1));
    let [_, _, cw, ch] = recipe.geometry.sanitized_crop();

    let (frame_w, frame_h) = if camera.crop_mode {
        (ori_w as f32, ori_h as f32)
    } else {
        ((ori_w as f32 * cw).max(1.0), (ori_h as f32 * ch).max(1.0))
    };

    let pad = 28.0_f32;
    let avail_w = (slot_w - pad * 2.0).max(1.0);
    let avail_h = (slot_h - pad * 2.0).max(1.0);
    let fit_scale = (avail_w / frame_w).min(avail_h / frame_h);
    let zoom = camera.zoom.max(0.05);
    let fw = frame_w * fit_scale * zoom;
    let fh = frame_h * fit_scale * zoom;

    let pan_x = camera.pan[0] * slot_w * 0.5;
    let pan_y = camera.pan[1] * slot_h * 0.5;
    let cx = slot_rect[0] + slot_w * 0.5 + pan_x;
    let cy = slot_rect[1] + slot_h * 0.5 + pan_y;

    let x0 = (cx - fw * 0.5).max(slot_rect[0]);
    let y0 = (cy - fh * 0.5).max(slot_rect[1]);
    let x1 = (cx + fw * 0.5).min(slot_rect[0] + slot_w);
    let y1 = (cy + fh * 0.5).min(slot_rect[1] + slot_h);

    [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)]
}

/// Clips an instance's rectangle against its Rune clip rectangle, returning `None` if completely
/// clipped away or degenerate.
#[inline]
pub fn clip_instance_rect(rect: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    if rect[2] <= 0.5 || rect[3] <= 0.5 {
        return None;
    }
    if clip == NO_CLIP {
        return Some(rect);
    }
    let x0 = rect[0].max(clip[0]);
    let y0 = rect[1].max(clip[1]);
    let x1 = (rect[0] + rect[2]).min(clip[2]);
    let y1 = (rect[1] + rect[3]).min(clip[3]);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 1.0 || h <= 1.0 {
        return None;
    }
    Some([x0, y0, w, h])
}

#[inline]
fn rect_strictly_inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

/// Converts a marked `KIND_RECT` Rune instance into a calibrated `rune_light::Prim`.
///
/// Automatically guards against nested children that inherited `MARK_CARD` (e.g., hairlines,
/// dots, or inner sub-panels inside a `studio_card`) so only genuine card/control surfaces become
/// shadow-casting occluders.
pub fn instance_to_prim(
    ins: &Instance,
    material: LightMaterial,
    scale: f32,
    srgb_blend: bool,
    last_card_rect: &mut Option<[f32; 4]>,
) -> Option<Prim> {
    if matches!(material, LightMaterial::Flat) {
        return None;
    }
    if ins.fill[3] < 0.12 {
        return None;
    }
    let rect = clip_instance_rect(ins.rect, ins.clip)?;

    // Because `El::mark` inherits to children with `mark == 0`, skip tiny rects (hairlines,
    // badges, dots) and nested inner rects strictly inside the card we just emitted.
    match material {
        LightMaterial::Card => {
            if rect[2] < 80.0 * scale || rect[3] < 24.0 * scale {
                return None;
            }
            if let Some(prev) = *last_card_rect
                && rect_strictly_inside(rect, prev)
            {
                return None;
            }
            *last_card_rect = Some(rect);
        }
        LightMaterial::Pill | LightMaterial::RailTile => {
            if rect[2] < 16.0 * scale || rect[3] < 14.0 * scale {
                return None;
            }
        }
        LightMaterial::Control => {
            if rect[2] < 14.0 * scale || rect[3] < 12.0 * scale {
                return None;
            }
        }
        LightMaterial::Thumb => {
            if rect[2] < 36.0 * scale || rect[3] < 36.0 * scale {
                return None;
            }
        }
        LightMaterial::Flat => return None,
    }

    let a = ins.fill[3].max(1e-4);
    let mut alb = [
        (ins.fill[0] / a).clamp(0.0, 1.0),
        (ins.fill[1] / a).clamp(0.0, 1.0),
        (ins.fill[2] / a).clamp(0.0, 1.0),
    ];
    if srgb_blend {
        alb = [
            srgb_decode(alb[0]),
            srgb_decode(alb[1]),
            srgb_decode(alb[2]),
        ];
    }

    // Preserve Rune's continuous corner radii (negative values select Apple squircle SDF in rune-light).
    let p = Prim::from_rune(rect, ins.radii).albedo(alb);
    let s = scale.max(0.5);

    Some(match material {
        LightMaterial::Card => p.raised(7.5 * s).bevel(3.4 * s, 2.2 * s).gloss(0.84, 0.25),
        LightMaterial::Pill => p
            .on(1.5 * s)
            .raised(4.5 * s)
            .bevel(2.8 * s, 1.7 * s)
            .gloss(0.88, 0.22),
        LightMaterial::Control => p
            .on(7.5 * s)
            .raised(2.6 * s)
            .bevel(2.6 * s, 1.2 * s)
            .gloss(0.74, 0.28),
        LightMaterial::RailTile => p.raised(6.0 * s).bevel(3.0 * s, 1.8 * s).gloss(0.86, 0.24),
        LightMaterial::Thumb => p.raised(5.5 * s).bevel(3.0 * s, 1.6 * s).gloss(0.76, 0.28),
        LightMaterial::Flat => return None,
    })
}

/// Calibrated `rune-light` `Settings` tuned for Dark Mode vs Light Mode across
/// `Subtle | Balanced | Studio` intensity levels.
///
/// `photo_rect` is used to normalize `Gi::emission` by the photograph's GI chord length so a
/// large full-frame glowing photograph never over-integrates inside 2D Radiance Cascades
/// (where `Scene::emission` has zero optical absorption `em.a == 0`).
pub fn lighting_settings(mode: AmbientLightingMode, dark: bool, photo_rect: [f32; 4]) -> Settings {
    // Average ray chord through the photo in GI texels (GI grid is 1/4 output device px).
    let diag_px = photo_rect[2].hypot(photo_rect[3]).max(120.0);
    let chord_gi = (diag_px * 0.16).max(36.0);
    let emit_gain = |target_rad: f32| (target_rad / chord_gi).clamp(0.001, 0.08);

    match (mode, dark) {
        (AmbientLightingMode::Off, _) => Settings::default(),

        // Dark Mode: deep obsidian studio chrome catching crisp directional specular bevel rims,
        // soft contact-hardening shadows, and a velvety localized photo aura (never blown out).
        (AmbientLightingMode::Subtle, true) => Settings {
            ambient: [0.88, 0.88, 0.90],
            exposure: 1.0,
            text: TextPolicy {
                floor: 0.90,
                ceiling: 1.12,
                lit: 0.65,
                specular: 0.06,
            },
            gi: Some(Gi {
                strength: 0.55,
                air: 0.018,
                bounce: 0.14,
                absorption: 0.34,
                emission: emit_gain(0.85),
            }),
            background_gloss: 0.24,
            background_roughness: 0.62,
            contact_ao: 0.28,
            rim: 0.90,
            shafts_over: 0.08,
            albedo_floor: 0.016,
            seed: 0.0,
            time: 0.0,
        },
        (AmbientLightingMode::Balanced, true) => Settings {
            ambient: [0.78, 0.79, 0.82],
            exposure: 1.0,
            text: TextPolicy {
                floor: 0.88,
                ceiling: 1.18,
                lit: 0.78,
                specular: 0.08,
            },
            gi: Some(Gi {
                strength: 0.92,
                air: 0.036,
                bounce: 0.20,
                absorption: 0.30,
                emission: emit_gain(1.45),
            }),
            background_gloss: 0.32,
            background_roughness: 0.56,
            contact_ao: 0.40,
            rim: 1.35,
            shafts_over: 0.10,
            albedo_floor: 0.026,
            seed: 0.0,
            time: 0.0,
        },
        (AmbientLightingMode::Studio, true) => Settings {
            ambient: [0.64, 0.65, 0.69],
            exposure: 1.02,
            text: TextPolicy {
                floor: 0.84,
                ceiling: 1.24,
                lit: 0.88,
                specular: 0.12,
            },
            gi: Some(Gi {
                strength: 1.35,
                air: 0.062,
                bounce: 0.28,
                absorption: 0.26,
                emission: emit_gain(2.25),
            }),
            background_gloss: 0.42,
            background_roughness: 0.48,
            contact_ao: 0.52,
            rim: 1.85,
            shafts_over: 0.12,
            albedo_floor: 0.038,
            seed: 0.0,
            time: 0.0,
        },

        // Light Mode: bright crisp gallery white cards with delicate warm/cool color spill from
        // the photo and tactile soft contact shadows (keeping high-key text & surfaces pristine).
        (AmbientLightingMode::Subtle, false) => Settings {
            ambient: [0.95, 0.95, 0.96],
            exposure: 1.0,
            text: TextPolicy {
                floor: 0.92,
                ceiling: 1.05,
                lit: 0.45,
                specular: 0.03,
            },
            gi: Some(Gi {
                strength: 0.28,
                air: 0.008,
                bounce: 0.10,
                absorption: 0.38,
                emission: emit_gain(0.65),
            }),
            background_gloss: 0.16,
            background_roughness: 0.72,
            contact_ao: 0.10,
            rim: 0.45,
            shafts_over: 0.05,
            albedo_floor: 0.008,
            seed: 0.0,
            time: 0.0,
        },
        (AmbientLightingMode::Balanced, false) => Settings {
            ambient: [0.90, 0.90, 0.92],
            exposure: 1.01,
            text: TextPolicy {
                floor: 0.90,
                ceiling: 1.08,
                lit: 0.58,
                specular: 0.05,
            },
            gi: Some(Gi {
                strength: 0.46,
                air: 0.015,
                bounce: 0.14,
                absorption: 0.32,
                emission: emit_gain(1.05),
            }),
            background_gloss: 0.22,
            background_roughness: 0.66,
            contact_ao: 0.15,
            rim: 0.68,
            shafts_over: 0.06,
            albedo_floor: 0.014,
            seed: 0.0,
            time: 0.0,
        },
        (AmbientLightingMode::Studio, false) => Settings {
            ambient: [0.83, 0.84, 0.87],
            exposure: 1.02,
            text: TextPolicy {
                floor: 0.86,
                ceiling: 1.12,
                lit: 0.70,
                specular: 0.07,
            },
            gi: Some(Gi {
                strength: 0.72,
                air: 0.026,
                bounce: 0.20,
                absorption: 0.28,
                emission: emit_gain(1.55),
            }),
            background_gloss: 0.28,
            background_roughness: 0.60,
            contact_ao: 0.22,
            rim: 0.95,
            shafts_over: 0.08,
            albedo_floor: 0.020,
            seed: 0.0,
            time: 0.0,
        },
    }
}

/// Intensity multiplier for directional photo lights across modes and themes.
#[inline]
pub const fn mode_light_gain(mode: AmbientLightingMode, dark: bool) -> f32 {
    match (mode, dark) {
        (AmbientLightingMode::Off, _) => 0.0,
        (AmbientLightingMode::Subtle, true) => 0.42,
        (AmbientLightingMode::Balanced, true) => 0.74,
        (AmbientLightingMode::Studio, true) => 1.12,
        (AmbientLightingMode::Subtle, false) => 0.14,
        (AmbientLightingMode::Balanced, false) => 0.24,
        (AmbientLightingMode::Studio, false) => 0.38,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_roundtrips_role_and_material() {
        assert_eq!(mark_role(0), LightRole::Chrome);
        assert_eq!(mark_material(0), LightMaterial::Flat);

        assert_eq!(mark_role(MARK_CARD), LightRole::Chrome);
        assert_eq!(mark_material(MARK_CARD), LightMaterial::Card);

        assert_eq!(mark_role(MARK_PILL), LightRole::Chrome);
        assert_eq!(mark_material(MARK_PILL), LightMaterial::Pill);

        assert_eq!(mark_role(MARK_OVERLAY), LightRole::Overlay);
        assert_eq!(mark_role(MARK_VIEWPORT_HUD), LightRole::ViewportHud);
        assert_eq!(mark_role(MARK_PHOTO_SLOT), LightRole::PhotoSlot);
    }

    #[test]
    fn photo_frame_rect_respects_rotation_and_crop() {
        let slot = [0.0, 88.0, 1800.0, 1200.0];
        let mut recipe = DevelopRecipe::default();
        let cam = ViewportCamera::default();
        let r0 = compute_photo_frame_rect(slot, [1200, 800], &recipe, &cam);
        assert!(r0[2] > r0[3], "landscape photo should be wider than tall");

        recipe.geometry.rotate_90 = 1;
        let r90 = compute_photo_frame_rect(slot, [1200, 800], &recipe, &cam);
        assert!(
            r90[3] > r90[2],
            "90° rotated photo should be taller than wide"
        );

        recipe.geometry.rotate_90 = 0;
        recipe.geometry.crop = [0.25, 0.0, 0.5, 1.0];
        let rc = compute_photo_frame_rect(slot, [1200, 800], &recipe, &cam);
        assert!(
            rc[2] < r0[2],
            "narrower crop should shrink fitted frame width"
        );
    }
}
