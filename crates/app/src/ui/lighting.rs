//! Compositor lighting marks, surface material taxonomy, and `rune-light` primitive mapping.
//!
//! Bit layout for `El::mark(u32)` values (matching Rune's `cursed-settings` / `lab` conventions):
//! - Bit 31 (`0x8000_0000`): always set for explicit marks (`0` inherits from parent).
//! - Bits 24..27: [`LightRole`] (`Chrome = 0`, `Overlay = 1`, `ViewportHud = 2`, `PhotoSlot = 3`).
//! - Bits 16..23: [`LightMaterial`] (`Flat = 0`, `Card = 1`, `Pill = 2`, `Control = 3`,
//!   `RailTile = 4`, `Thumb = 5`).

use darkrune_core::{DevelopRecipe, ViewportCamera};
use rune::color::srgb_decode;
use rune::render::{Instance, KIND_GRADIENT, KIND_RECT, NO_CLIP};
use rune_light::{Gi, Prim, Settings, TextPolicy};

use crate::ui::appearance::{AmbientLightingMode, AmbientShadowMode};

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

#[inline]
fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] - 0.5
        && b[0] < a[0] + a[2] - 0.5
        && a[1] < b[1] + b[3] - 0.5
        && b[1] < a[1] + a[3] - 0.5
}

/// Intersects two clip rectangles (handling Rune's `NO_CLIP` sentinel).
#[inline]
pub fn intersect_clip_rects(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if a == NO_CLIP {
        return b;
    }
    if b == NO_CLIP {
        return a;
    }
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}

/// Painter-order elevation context tracked while translating Rune UI instances into `rune-light`
/// primitives so controls and pills inside cards sit cleanly on top of their parent surface
/// (never sunken below a card's top z) and nested duplicate rects are filtered out.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrimStack {
    pub last_card: Option<([f32; 4], f32)>,
    pub last_control: Option<([f32; 4], f32)>,
}

/// Physical extrusion heights `(card_h, ctrl_h, pill_card_h, pill_floor_h, pill_ctrl_h, rail_h, thumb_h)`
/// in logical points before multiplying by display scale, decoupled via [`AmbientShadowMode`].
#[inline]
pub const fn shadow_elevation_heights(
    shadows: AmbientShadowMode,
    dark: bool,
) -> (f32, f32, f32, f32, f32, f32, f32) {
    match (shadows, dark) {
        // Pure photo glow & directional bevel glints with virtually zero cast-shadow throw.
        (AmbientShadowMode::Off, _) => (0.6, 0.4, 0.5, 0.6, 0.4, 0.6, 0.6),
        // Airy soft shadows — crisp gallery Light Mode and calm obsidian Dark Mode.
        (AmbientShadowMode::Soft, false) => (3.2, 1.4, 1.8, 2.4, 1.3, 2.6, 2.6),
        (AmbientShadowMode::Soft, true) => (5.5, 2.2, 2.8, 3.6, 2.0, 4.5, 4.2),
        // Sculptural deep darkroom cast shadows.
        (AmbientShadowMode::Deep, false) => (5.0, 2.0, 2.5, 3.2, 1.8, 4.0, 3.8),
        (AmbientShadowMode::Deep, true) => (7.5, 2.8, 3.4, 4.5, 2.4, 6.0, 5.5),
    }
}

/// Converts a marked `KIND_RECT` or `KIND_GRADIENT` Rune instance into a calibrated
/// `rune_light::Prim`.
///
/// Automatically guards against nested children that inherited `MARK_CARD` or `MARK_CONTROL`
/// (e.g., hairlines, progress fills, or inner sub-panels) and elevates `Control` / `Pill`
/// surfaces relative to any enclosing `Card` or `Control` so sidebar sliders, chips, thumbs,
/// and buttons catch directional specular rims without self-shadowing.
#[allow(clippy::too_many_arguments)]
pub fn instance_to_prim(
    ins: &Instance,
    material: LightMaterial,
    scale: f32,
    srgb_blend: bool,
    dark: bool,
    shadows: AmbientShadowMode,
    eff_op: f32,
    extra_clip: [f32; 4],
    stack: &mut PrimStack,
) -> Option<Prim> {
    if matches!(material, LightMaterial::Flat) {
        return None;
    }
    let is_rect = ins.params[1] == KIND_RECT;
    let is_grad = ins.params[1] == KIND_GRADIENT && ins.params[0] == 0.0;
    if !is_rect && !is_grad {
        return None;
    }
    let fill_alpha = if is_grad {
        ins.fill[3].max(ins.uv[3])
    } else {
        ins.fill[3]
    };
    if fill_alpha * eff_op.clamp(0.0, 1.0) < 0.06 {
        return None;
    }
    let effective_clip = intersect_clip_rects(ins.clip, extra_clip);
    let rect = clip_instance_rect(ins.rect, effective_clip)?;
    let s = scale.max(0.5);

    let (card_h, ctrl_h, pill_card_h, pill_floor_h, pill_ctrl_h, rail_h, thumb_h) =
        shadow_elevation_heights(shadows, dark);
    let floor_base_z = if shadows == AmbientShadowMode::Off {
        0.2 * s
    } else {
        1.2 * s
    };

    let inside_card = stack
        .last_card
        .filter(|(prev, _)| rect_strictly_inside(rect, *prev))
        .map(|(_, top_z)| top_z);
    let inside_control = stack
        .last_control
        .filter(|(prev, _)| rect_strictly_inside(rect, *prev))
        .map(|(_, top_z)| top_z);
    let over_control = stack
        .last_control
        .filter(|(prev, _)| rects_overlap(rect, *prev))
        .map(|(_, top_z)| top_z);

    // Because `El::mark` inherits to children with `mark == 0`, skip tiny rects and duplicate
    // nested rects of the same material tier strictly inside the parent we just emitted.
    match material {
        LightMaterial::Card => {
            // Validate minimum card dimensions against pre-clip `ins.rect` so partially scrolled
            // cards (< 24pt visible strip) stay in `PrimStack` and keep their child controls elevated.
            if ins.rect[2] < 80.0 * s || ins.rect[3] < 24.0 * s {
                return None;
            }
            if inside_card.is_some() {
                return None;
            }
            stack.last_card = Some((rect, card_h * s));
            stack.last_control = None;
        }
        LightMaterial::Pill => {
            if rect[2] < 12.0 * s || rect[3] < 12.0 * s {
                return None;
            }
        }
        LightMaterial::RailTile => {
            if rect[2] < 16.0 * s || rect[3] < 14.0 * s {
                return None;
            }
        }
        LightMaterial::Control => {
            if rect[2] < 14.0 * s || rect[3] < 4.0 * s {
                return None;
            }
            if inside_control.is_some() {
                return None;
            }
        }
        LightMaterial::Thumb => {
            if rect[2] < 36.0 * s || rect[3] < 36.0 * s {
                return None;
            }
        }
        LightMaterial::Flat => return None,
    }

    let src_fill = if is_grad && ins.fill[3] < 0.06 {
        ins.uv
    } else {
        ins.fill
    };
    let a = src_fill[3].max(1e-4);
    let mut alb = [
        (src_fill[0] / a).clamp(0.0, 1.0),
        (src_fill[1] / a).clamp(0.0, 1.0),
        (src_fill[2] / a).clamp(0.0, 1.0),
    ];
    if srgb_blend {
        alb = [
            srgb_decode(alb[0]),
            srgb_decode(alb[1]),
            srgb_decode(alb[2]),
        ];
    }

    // Use smooth circular-arc SDF radii in rune-light so directional specular bevel rims
    // transition seamlessly from curved corners onto straight edges without a 1px squircle step.
    let p = Prim::from_rune(rect, ins.radii.map(f32::abs)).albedo(alb);
    let min_dim = rect[2].min(rect[3]);

    Some(match material {
        LightMaterial::Card => {
            let bw = (3.4 * s).min(min_dim * 0.45).max(0.5);
            let bh = (2.2 * s).min(min_dim * 0.28).max(0.5);
            p.raised(card_h * s).bevel(bw, bh).gloss(0.84, 0.25)
        }
        LightMaterial::Pill => {
            let (base_z, raise_h) = if let Some(ctrl_top) = over_control {
                (ctrl_top, pill_ctrl_h * s)
            } else if let Some(card_top) = inside_card {
                (card_top, pill_card_h * s)
            } else {
                (floor_base_z, pill_floor_h * s)
            };
            // Smooth satin bevel so continuous squircle corners stay silky without sharp specular steps.
            let bw = (2.0 * s).min(min_dim * 0.38).max(0.5);
            let bh = (1.1 * s).min(min_dim * 0.22).max(0.5);
            p.on(base_z).raised(raise_h).bevel(bw, bh).gloss(0.60, 0.36)
        }
        LightMaterial::Control => {
            let base_z = inside_card.unwrap_or(floor_base_z);
            let raise_h = ctrl_h * s;
            stack.last_control = Some((rect, base_z + raise_h));
            // Restrained matte anodized micro-bevel on recessed tracks/controls so nested
            // elevated pills (`MARK_PILL`) sit cleanly inside without competing double rims.
            let bw = (1.4 * s).min(min_dim * 0.32).max(0.5);
            let bh = (0.7 * s).min(min_dim * 0.18).max(0.5);
            p.on(base_z).raised(raise_h).bevel(bw, bh).gloss(0.42, 0.44)
        }
        LightMaterial::RailTile => {
            let bw = (3.0 * s).min(min_dim * 0.45).max(0.5);
            let bh = (1.8 * s).min(min_dim * 0.28).max(0.5);
            p.raised(rail_h * s).bevel(bw, bh).gloss(0.86, 0.24)
        }
        LightMaterial::Thumb => {
            let bw = (3.0 * s).min(min_dim * 0.45).max(0.5);
            let bh = (1.6 * s).min(min_dim * 0.28).max(0.5);
            p.raised(thumb_h * s).bevel(bw, bh).gloss(0.76, 0.28)
        }
        LightMaterial::Flat => return None,
    })
}

/// Calibrated `rune-light` `Settings` tuned for Dark Mode vs Light Mode across
/// `Subtle | Balanced | Studio` photo light levels with decoupled [`AmbientShadowMode`].
///
/// `photo_rect` is used to normalize `Gi::emission` by the photograph's GI chord length so a
/// large full-frame glowing photograph never over-integrates inside 2D Radiance Cascades
/// (where `Scene::emission` has zero optical absorption `em.a == 0`).
pub fn lighting_settings(
    mode: AmbientLightingMode,
    shadows: AmbientShadowMode,
    dark: bool,
    photo_rect: [f32; 4],
) -> Settings {
    // Average ray chord through the photo in GI texels (GI grid is 1/4 output device px).
    let diag_px = photo_rect[2].hypot(photo_rect[3]).max(120.0);
    let chord_gi = (diag_px * 0.16).max(36.0);
    let emit_gain = |target_rad: f32| (target_rad / chord_gi).clamp(0.001, 0.08);

    let ao = match (shadows, mode, dark) {
        (AmbientShadowMode::Off, _, _) | (_, AmbientLightingMode::Off, _) => 0.0,
        (AmbientShadowMode::Soft, AmbientLightingMode::Subtle, true) => 0.16,
        (AmbientShadowMode::Soft, AmbientLightingMode::Balanced, true) => 0.24,
        (AmbientShadowMode::Soft, AmbientLightingMode::Studio, true) => 0.34,
        (AmbientShadowMode::Deep, AmbientLightingMode::Subtle, true) => 0.28,
        (AmbientShadowMode::Deep, AmbientLightingMode::Balanced, true) => 0.40,
        (AmbientShadowMode::Deep, AmbientLightingMode::Studio, true) => 0.52,
        (AmbientShadowMode::Soft, AmbientLightingMode::Subtle, false) => 0.025,
        (AmbientShadowMode::Soft, AmbientLightingMode::Balanced, false) => 0.04,
        (AmbientShadowMode::Soft, AmbientLightingMode::Studio, false) => 0.055,
        (AmbientShadowMode::Deep, AmbientLightingMode::Subtle, false) => 0.06,
        (AmbientShadowMode::Deep, AmbientLightingMode::Balanced, false) => 0.09,
        (AmbientShadowMode::Deep, AmbientLightingMode::Studio, false) => 0.12,
    };

    match (mode, dark) {
        (AmbientLightingMode::Off, _) => Settings::default(),

        // Dark Mode: deep obsidian studio chrome catching crisp directional specular bevel rims,
        // decoupled contact-hardening shadows, and a velvety localized photo aura.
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
            contact_ao: ao,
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
            contact_ao: ao,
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
            contact_ao: ao,
            rim: 1.85,
            shafts_over: 0.12,
            albedo_floor: 0.038,
            seed: 0.0,
            time: 0.0,
        },

        // Light Mode: bright airy gallery white cards with clean photo color spill and
        // decoupled contact AO so Studio mode stays crisp and never turns muddy gray.
        (AmbientLightingMode::Subtle, false) => Settings {
            ambient: [0.97, 0.97, 0.98],
            exposure: 1.0,
            text: TextPolicy {
                floor: 0.93,
                ceiling: 1.05,
                lit: 0.42,
                specular: 0.03,
            },
            gi: Some(Gi {
                strength: 0.26,
                air: 0.008,
                bounce: 0.10,
                absorption: 0.38,
                emission: emit_gain(0.65),
            }),
            background_gloss: 0.16,
            background_roughness: 0.72,
            contact_ao: ao,
            rim: 0.45,
            shafts_over: 0.04,
            albedo_floor: 0.008,
            seed: 0.0,
            time: 0.0,
        },
        (AmbientLightingMode::Balanced, false) => Settings {
            ambient: [0.95, 0.95, 0.96],
            exposure: 1.01,
            text: TextPolicy {
                floor: 0.92,
                ceiling: 1.08,
                lit: 0.54,
                specular: 0.05,
            },
            gi: Some(Gi {
                strength: 0.44,
                air: 0.015,
                bounce: 0.14,
                absorption: 0.32,
                emission: emit_gain(1.05),
            }),
            background_gloss: 0.22,
            background_roughness: 0.66,
            contact_ao: ao,
            rim: 0.68,
            shafts_over: 0.05,
            albedo_floor: 0.012,
            seed: 0.0,
            time: 0.0,
        },
        (AmbientLightingMode::Studio, false) => Settings {
            ambient: [0.93, 0.93, 0.95],
            exposure: 1.02,
            text: TextPolicy {
                floor: 0.90,
                ceiling: 1.12,
                lit: 0.66,
                specular: 0.07,
            },
            gi: Some(Gi {
                strength: 0.68,
                air: 0.024,
                bounce: 0.20,
                absorption: 0.28,
                emission: emit_gain(1.55),
            }),
            background_gloss: 0.28,
            background_roughness: 0.60,
            contact_ao: ao,
            rim: 0.95,
            shafts_over: 0.07,
            albedo_floor: 0.016,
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

    fn make_rect_instance(rect: [f32; 4], alpha: f32) -> Instance {
        Instance {
            rect,
            radii: [6.0; 4],
            fill: [0.18 * alpha, 0.18 * alpha, 0.20 * alpha, alpha],
            border: [0.0; 4],
            clip: NO_CLIP,
            uv: [0.0; 4],
            params: [0.0, KIND_RECT, 0.0, 0.0],
            fade: [0; 4],
        }
    }

    #[test]
    fn prim_stack_elevates_controls_and_pills_above_enclosing_cards() {
        let mut stack = PrimStack::default();
        let scale = 2.0;
        let shadows = AmbientShadowMode::Deep;
        let dark = true;

        // 1. Card at [100, 100, 520, 400] sits at z = [0, 7.5 * s] = [0, 15].
        let card_ins = make_rect_instance([100.0, 100.0, 520.0, 400.0], 1.0);
        let card = instance_to_prim(
            &card_ins,
            LightMaterial::Card,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("card emits prim");
        assert!((card.z[0] - 0.0).abs() < 1e-4);
        assert!((card.z[1] - 15.0).abs() < 1e-4);

        // Nested unmarked child inheriting MARK_CARD is skipped.
        let nested_card = make_rect_instance([120.0, 140.0, 480.0, 60.0], 1.0);
        assert!(
            instance_to_prim(
                &nested_card,
                LightMaterial::Card,
                scale,
                true,
                dark,
                shadows,
                1.0,
                NO_CLIP,
                &mut stack
            )
            .is_none(),
            "nested card rect inside parent card must be culled"
        );

        // 2. Thin 10pt (20px @2x) spectral slider bar inside the card sits ON TOP of card (z[0] = 15).
        let bar_ins = make_rect_instance([120.0, 200.0, 460.0, 20.0], 1.0);
        let bar = instance_to_prim(
            &bar_ins,
            LightMaterial::Control,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("10pt spectral bar emits Control prim");
        assert!(
            bar.z[0] >= card.z[1] - 1e-4,
            "control inside card must sit at or above card top z1"
        );
        assert!(bar.z[1] > bar.z[0]);

        // 3. 16pt (32px @2x) slider thumb overlapping the 10pt bar sits ON TOP of the bar.
        let thumb_ins = make_rect_instance([300.0, 194.0, 32.0, 32.0], 1.0);
        let thumb = instance_to_prim(
            &thumb_ins,
            LightMaterial::Pill,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("overlapping slider thumb emits Pill prim");
        assert!(
            thumb.z[0] >= bar.z[1] - 1e-4,
            "thumb overlapping control must sit on top of control z1"
        );

        // 3b. 4.5pt (9px @2x) ThinRing slider track emits Control prim & ring thumb sits on top.
        let thin_track_ins = make_rect_instance([120.0, 235.0, 460.0, 9.0], 1.0);
        let thin_track = instance_to_prim(
            &thin_track_ins,
            LightMaterial::Control,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("4.5pt ThinRing track emits Control prim");
        assert!(thin_track.z[0] >= card.z[1] - 1e-4);
        let ring_thumb_ins = make_rect_instance([320.0, 223.0, 32.0, 32.0], 1.0);
        let ring_thumb = instance_to_prim(
            &ring_thumb_ins,
            LightMaterial::Pill,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("ThinRing thumb emits Pill prim");
        assert!(
            ring_thumb.z[0] >= thin_track.z[1] - 1e-4,
            "ThinRing thumb must sit above ThinRing track"
        );

        // 4. Low-alpha (0.085) active chip inside the card (not overlapping the bar) sits ON TOP of card.
        let chip_ins = make_rect_instance([120.0, 260.0, 180.0, 48.0], 0.085);
        let chip = instance_to_prim(
            &chip_ins,
            LightMaterial::Pill,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("light-mode accent_soft pill (alpha 0.085) emits Pill prim");
        assert!(
            chip.z[0] >= card.z[1] - 1e-4,
            "pill inside card must never sink below card top z1"
        );
        assert!(chip.z[1] > card.z[1]);

        // 4b. Dimmed layer (eff_op = 0.42) multiplies fill_alpha: 0.075 * 0.42 = 0.0315 < 0.06 -> culled.
        let dimmed_chip_ins = make_rect_instance([120.0, 260.0, 180.0, 48.0], 0.075);
        assert!(
            instance_to_prim(
                &dimmed_chip_ins,
                LightMaterial::Pill,
                scale,
                true,
                dark,
                shadows,
                0.42,
                NO_CLIP,
                &mut stack,
            )
            .is_none(),
            "dimmed low-alpha pill with fill_alpha * eff_op < 0.06 must be culled"
        );

        // 5. Transparent rest-state ghost button (alpha 0.0) emits no prim.
        let ghost_ins = make_rect_instance([120.0, 330.0, 140.0, 48.0], 0.0);
        assert!(
            instance_to_prim(
                &ghost_ins,
                LightMaterial::Pill,
                scale,
                true,
                dark,
                shadows,
                1.0,
                NO_CLIP,
                &mut stack
            )
            .is_none()
        );

        // 6. Toolbar pill outside the card sits on chrome floor [1.2*s, (1.2+4.5)*s].
        let toolbar_pill = make_rect_instance([20.0, 12.0, 160.0, 56.0], 1.0);
        let tb = instance_to_prim(
            &toolbar_pill,
            LightMaterial::Pill,
            scale,
            true,
            dark,
            shadows,
            1.0,
            NO_CLIP,
            &mut stack,
        )
        .expect("toolbar pill emits prim");
        assert!((tb.z[0] - 2.4).abs() < 1e-4);
        assert!((tb.z[1] - 11.4).abs() < 1e-4);

        // 7. Partially scrolled card (< 24pt visible strip after clip) stays in PrimStack so
        //    visible child controls inside the strip remain elevated above the card and bevels clamp.
        let mut scroll_stack = PrimStack::default();
        let scroll_clip = [0.0, 0.0, 1000.0, 120.0];
        let scrolled_card_ins = make_rect_instance([100.0, 100.0, 520.0, 300.0], 1.0);
        let scrolled_card = instance_to_prim(
            &scrolled_card_ins,
            LightMaterial::Card,
            scale,
            true,
            dark,
            shadows,
            1.0,
            scroll_clip,
            &mut scroll_stack,
        )
        .expect("scrolled card with < 24pt visible strip still emits Card prim");
        assert!((scrolled_card.rect[3] - 20.0).abs() < 1e-4);
        assert!((scrolled_card.z[1] - 15.0).abs() < 1e-4);
        let strip_ctrl_ins = make_rect_instance([120.0, 104.0, 200.0, 12.0], 1.0);
        let strip_ctrl = instance_to_prim(
            &strip_ctrl_ins,
            LightMaterial::Control,
            scale,
            true,
            dark,
            shadows,
            1.0,
            scroll_clip,
            &mut scroll_stack,
        )
        .expect("control inside scrolled card strip emits Control prim");
        assert!(
            strip_ctrl.z[0] >= scrolled_card.z[1] - 1e-4,
            "control inside scrolled card strip must stay elevated above card"
        );
    }

    #[test]
    fn ambient_shadows_decouple_contact_ao_and_keep_light_mode_airy() {
        let photo = [400.0, 88.0, 960.0, 720.0];
        let off = lighting_settings(
            AmbientLightingMode::Studio,
            AmbientShadowMode::Off,
            false,
            photo,
        );
        let soft = lighting_settings(
            AmbientLightingMode::Studio,
            AmbientShadowMode::Soft,
            false,
            photo,
        );
        let deep = lighting_settings(
            AmbientLightingMode::Studio,
            AmbientShadowMode::Deep,
            false,
            photo,
        );

        assert_eq!(off.contact_ao, 0.0, "Off shadows must zero contact AO");
        assert!(
            off.rim > 0.5 && off.gi.is_some(),
            "Off shadows must still keep photo GI glow and directional bevel rims"
        );
        assert!(
            soft.contact_ao > 0.0 && soft.contact_ao < 0.08,
            "Light Studio Soft AO should stay airy, got {}",
            soft.contact_ao
        );
        assert!(deep.contact_ao > soft.contact_ao);
        assert!(
            soft.ambient[0] >= 0.92,
            "Light Studio ambient must stay bright & crisp, got {:?}",
            soft.ambient
        );

        // Verify card extrusion height scales cleanly: Off < Soft(Light) < Deep(Light) < Deep(Dark)
        let (h_off, ..) = shadow_elevation_heights(AmbientShadowMode::Off, false);
        let (h_soft_light, ..) = shadow_elevation_heights(AmbientShadowMode::Soft, false);
        let (h_deep_light, ..) = shadow_elevation_heights(AmbientShadowMode::Deep, false);
        let (h_deep_dark, ..) = shadow_elevation_heights(AmbientShadowMode::Deep, true);
        assert!(h_off < h_soft_light);
        assert!(h_soft_light < h_deep_light);
        assert!(h_deep_light < h_deep_dark);
    }

    #[test]
    fn light_inspector_emits_control_and_pill_prims_inside_cards() {
        use crate::state::{AppState, InspectorTab};
        use crate::ui::appearance::{AmbientLightingMode, AmbientShadowMode};
        use crate::workspace_state::ActiveInspectorPanel;
        use rune::render::{KIND_LAYER, KIND_LAYER_END};
        use rune::{Env, Runtime};

        let mut app = AppState::default();
        app.appearance.ambient_lighting = AmbientLightingMode::Studio;
        app.appearance.ambient_shadows = AmbientShadowMode::Soft;
        app.active_tab = InspectorTab::Light;
        app.workspace.active_panel = ActiveInspectorPanel::BuiltIn(InspectorTab::Light);
        app.base_open = true;
        app.wb_open = true;
        app.tone_open = true;

        let mut rt = Runtime::new(app, crate::view, (1440.0, 900.0), Env::new(true, 2.0));
        rt.track_marks = true;
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let mut stack = PrimStack::default();
        let mut layers: Vec<(f32, bool, [f32; 4])> = Vec::new();
        let mut cards = 0usize;
        let mut controls_in_cards = 0usize;
        let mut pills_in_cards = 0usize;
        let (card_h, ..) = shadow_elevation_heights(AmbientShadowMode::Soft, true);
        let card_top_z = card_h * 2.0;

        for (i, ins) in rt.instances.iter().enumerate() {
            let mark = rt.marks.get(i).copied().unwrap_or(0);
            let kind = ins.params[1];
            let role = mark_role(mark);
            if role != LightRole::Chrome {
                continue;
            }
            if kind == KIND_LAYER {
                let (p_op, p_turn, p_clip) =
                    layers.last().copied().unwrap_or((1.0, false, NO_CLIP));
                let op = p_op * ins.fill[3].clamp(0.0, 1.0);
                let turned = p_turn || ins.border[1].abs() > 1e-4;
                let clip = intersect_clip_rects(p_clip, ins.clip);
                layers.push((op, turned, clip));
                continue;
            }
            if kind == KIND_LAYER_END {
                layers.pop();
                continue;
            }
            let (eff_op, eff_turned, eff_clip) =
                layers.last().copied().unwrap_or((1.0, false, NO_CLIP));
            if eff_turned || eff_op < 0.35 {
                continue;
            }
            let mat = mark_material(mark);
            if let Some(prim) = instance_to_prim(
                ins,
                mat,
                2.0,
                true,
                true,
                AmbientShadowMode::Soft,
                eff_op,
                eff_clip,
                &mut stack,
            ) {
                match mat {
                    LightMaterial::Card => cards += 1,
                    LightMaterial::Control if prim.z[0] >= card_top_z - 1e-3 => {
                        controls_in_cards += 1;
                    }
                    LightMaterial::Pill if prim.z[0] >= card_top_z - 1e-3 => pills_in_cards += 1,
                    _ => {}
                }
            }
        }

        // Histogram + Base Characteristics + White Balance + Exposure & Tone cards
        assert!(cards >= 4, "expected >= 4 inspector cards, got {cards}");
        // Camera profile dropdown, Film Curve buttons, Advanced disclosure, WB Preset,
        // Temp & Tint spectral bars, Exposure/Contrast/Brightness/Saturation/HDR capsule sliders
        assert!(
            controls_in_cards >= 10,
            "expected >= 10 lit controls (sliders, buttons, rows) inside inspector cards, got {controls_in_cards}"
        );
        // Active Film Curve pill, Temp & Tint thumbs, active buttons
        assert!(
            pills_in_cards >= 3,
            "expected >= 3 elevated pills/thumbs inside inspector cards, got {pills_in_cards}"
        );
    }

    /// CI guardrail enforcing the Ambient Lighting Surface Marking Rule (AGENTS.md &
    /// docs/ENGINEERING_GUIDELINES.md): every visible filled interactive control (`slider`,
    /// `switch`, `radio`, `checkbox`, `button`, `textbox`) rendered inside an inspector card
    /// across ALL inspector tabs MUST emit a `rune-light` `Control` or `Pill` primitive sitting
    /// above its enclosing card rather than inheriting `MARK_CARD` or opting out with `MARK_FLAT`.
    #[test]
    fn all_inspector_tabs_interactive_controls_emit_light_prims() {
        use crate::state::{AppState, InspectorTab};
        use crate::ui::appearance::{
            AmbientLightingMode, AmbientShadowMode, SliderStyle, ThemeMode,
        };
        use crate::workspace_state::ActiveInspectorPanel;
        use rune::render::{KIND_LAYER, KIND_LAYER_END};
        use rune::{Env, Runtime};

        let tabs = [
            InspectorTab::Studio,
            InspectorTab::Light,
            InspectorTab::Color,
            InspectorTab::Detail,
            InspectorTab::Crop,
            InspectorTab::Layers,
            InspectorTab::Presets,
            InspectorTab::Metadata,
        ];
        let scale = 2.0_f32;
        let mut violations: Vec<String> = Vec::new();

        for dark in [true, false] {
            for slider_style in SliderStyle::ALL {
                for tab in tabs {
                    let mut app = AppState::default();
                    app.appearance.theme_mode = if dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    };
                    app.appearance.slider_style = slider_style;
                    app.appearance.ambient_lighting = AmbientLightingMode::Studio;
                    app.active_tab = tab;
                    app.workspace.active_panel = ActiveInspectorPanel::BuiltIn(tab);
                    // Expand all section cards & advanced disclosures so every tab's controls are audited.
                    app.base_open = true;
                    app.base_advanced_open = true;
                    app.wb_open = true;
                    app.wb_presets_open = true;
                    app.tone_open = true;
                    app.tone_advanced_open = true;
                    app.levels_open = true;
                    app.levels_advanced_open = true;
                    app.curve_open = true;
                    app.color_balance_open = true;
                    app.presence_open = true;
                    app.bw_open = true;
                    app.bw_split_open = true;
                    app.hsl_open = true;
                    app.clarity_open = true;
                    app.clarity_advanced_open = true;
                    app.sharpen_open = true;
                    app.sharpen_advanced_open = true;
                    app.nr_open = true;
                    app.nr_advanced_open = true;
                    app.grain_open = true;
                    app.grain_advanced_open = true;
                    app.vignette_open = true;
                    app.vignette_advanced_open = true;
                    app.crop_open = true;
                    app.crop_advanced_open = true;
                    app.rotate_open = true;
                    app.keystone_open = true;
                    app.keystone_advanced_open = true;
                    app.lens_open = true;
                    app.lens_advanced_open = true;
                    app.grid_open = true;
                    app.styles_open = true;
                    app.variants_open = true;
                    app.user_styles_open = true;
                    app.user_styles_advanced_open = true;
                    app.clipboard_open = true;
                    app.clipboard_groups_open = true;
                    app.film_neg_open = true;
                    app.layers_open = true;
                    app.heal_open = true;
                    app.heal_advanced_open = true;
                    app.batch_rename_open = true;
                    app.iptc_open = true;
                    app.smart_albums_open = true;
                    app.studio.creative_stack_open = true;

                    let mut rt =
                        Runtime::new(app, crate::view, (1440.0, 4800.0), Env::new(dark, scale));
                    rt.track_marks = true;
                    rt.frame(0.0);
                    rt.frame(1.0 / 60.0);

                    let mut stack = PrimStack::default();
                    let mut layers: Vec<(f32, bool, [f32; 4])> = Vec::new();
                    let mut card_rects: Vec<[f32; 4]> = Vec::new();
                    let mut lit_control_rects: Vec<[f32; 4]> = Vec::new();
                    let mut filled_rects: Vec<[f32; 4]> = Vec::new();
                    let (card_h, ..) = shadow_elevation_heights(AmbientShadowMode::Soft, dark);
                    let card_top_z = card_h * scale;

                    for (i, ins) in rt.instances.iter().enumerate() {
                        let mark = rt.marks.get(i).copied().unwrap_or(0);
                        let kind = ins.params[1];
                        let role = mark_role(mark);
                        if role != LightRole::Chrome {
                            continue;
                        }
                        if kind == KIND_LAYER {
                            let (p_op, p_turn, p_clip) =
                                layers.last().copied().unwrap_or((1.0, false, NO_CLIP));
                            let op = p_op * ins.fill[3].clamp(0.0, 1.0);
                            let turned = p_turn || ins.border[1].abs() > 1e-4;
                            let clip = intersect_clip_rects(p_clip, ins.clip);
                            layers.push((op, turned, clip));
                            continue;
                        }
                        if kind == KIND_LAYER_END {
                            layers.pop();
                            continue;
                        }
                        let (eff_op, eff_turned, eff_clip) =
                            layers.last().copied().unwrap_or((1.0, false, NO_CLIP));
                        if eff_turned || eff_op < 0.35 {
                            continue;
                        }

                        let is_rect = kind == KIND_RECT;
                        let is_grad = kind == KIND_GRADIENT && ins.params[0] == 0.0;
                        if is_rect || is_grad {
                            let alpha = if is_grad {
                                ins.fill[3].max(ins.uv[3])
                            } else {
                                ins.fill[3]
                            };
                            if alpha * eff_op >= 0.06
                                && let Some(r) = clip_instance_rect(
                                    ins.rect,
                                    intersect_clip_rects(ins.clip, eff_clip),
                                )
                                && r[2] >= 14.0 * scale
                                && r[3] >= 4.0 * scale
                            {
                                filled_rects.push(r);
                            }
                        }

                        let mat = mark_material(mark);
                        if let Some(prim) = instance_to_prim(
                            ins,
                            mat,
                            scale,
                            true,
                            dark,
                            AmbientShadowMode::Soft,
                            eff_op,
                            eff_clip,
                            &mut stack,
                        ) {
                            match mat {
                                LightMaterial::Card => card_rects.push(prim.rect),
                                LightMaterial::Control | LightMaterial::Pill
                                    if card_rects
                                        .iter()
                                        .any(|c| rect_strictly_inside(prim.rect, *c)) =>
                                {
                                    assert!(
                                        prim.z[0] >= card_top_z - 1e-3,
                                        "dark={dark} style={slider_style:?} tab={tab:?}: prim {:?} inside card sank to z0={} < card top {}",
                                        prim.rect,
                                        prim.z[0],
                                        card_top_z
                                    );
                                    lit_control_rects.push(prim.rect);
                                }
                                _ => {}
                            }
                        }
                    }

                    assert!(
                        !card_rects.is_empty(),
                        "dark={dark} style={slider_style:?} tab={tab:?} should emit at least one lit Card prim"
                    );
                    assert!(
                        !lit_control_rects.is_empty(),
                        "dark={dark} style={slider_style:?} tab={tab:?} should emit at least one lit Control/Pill prim inside its cards"
                    );

                    for elem in rt.elements() {
                        if elem.exiting || elem.inert {
                            continue;
                        }
                        if !matches!(
                            elem.role,
                            "slider" | "switch" | "radio" | "checkbox" | "button" | "textbox"
                        ) {
                            continue;
                        }
                        let dev = [
                            elem.rect[0] * scale,
                            elem.rect[1] * scale,
                            elem.rect[2] * scale,
                            elem.rect[3] * scale,
                        ];
                        if dev[2] < 14.0 * scale || dev[3] < 4.0 * scale {
                            continue;
                        }
                        // Only audit controls strictly inside a lit inspector card (excluding the card itself).
                        let inside_card = card_rects.iter().any(|c| {
                            rect_strictly_inside(dev, *c)
                                && (dev[2] < c[2] - 2.0 || dev[3] < c[3] - 2.0)
                        });
                        if !inside_card {
                            continue;
                        }
                        // Check whether this control actually paints a visible filled surface (skipping
                        // rest-state transparent Ghost buttons, borderless collapse headers, and info icons).
                        let has_visible_fill = filled_rects.iter().any(|fr| {
                            if elem.role == "slider" || elem.role == "switch" {
                                rect_strictly_inside(*fr, dev)
                            } else {
                                (fr[0] - dev[0]).abs() <= 4.0
                                    && (fr[1] - dev[1]).abs() <= 4.0
                                    && (fr[2] - dev[2]).abs() <= 4.0
                                    && (fr[3] - dev[3]).abs() <= 4.0
                            }
                        });
                        if !has_visible_fill {
                            continue;
                        }

                        // Require exact (<= 4.0px) bounds match for button/radio/checkbox/textbox
                        // so unmarked controls containing a small child badge/pill cannot slip through.
                        let has_lit_prim = lit_control_rects.iter().any(|lr| {
                            if elem.role == "slider" || elem.role == "switch" {
                                rect_strictly_inside(*lr, dev)
                                    || (rects_overlap(*lr, dev)
                                        && (lr[0] - dev[0]).abs() <= 4.0
                                        && (lr[1] - dev[1]).abs() <= 4.0)
                            } else {
                                (lr[0] - dev[0]).abs() <= 4.0
                                    && (lr[1] - dev[1]).abs() <= 4.0
                                    && (lr[2] - dev[2]).abs() <= 4.0
                                    && (lr[3] - dev[3]).abs() <= 4.0
                            }
                        });
                        if !has_lit_prim {
                            violations.push(format!(
                                "dark={dark} style={slider_style:?} tab={tab:?} key={:?} role={} label={:?} rect={:?}",
                                elem.key, elem.role, elem.label, elem.rect
                            ));
                        }
                    }
                }
            }
        }

        assert!(
            violations.is_empty(),
            "Found {} filled interactive control(s) inside inspector cards that emitted no rune-light Control/Pill prim (add `.mark(MARK_CONTROL)` / `.mark(MARK_PILL)` or use Studio* widgets — see AGENTS.md & docs/ENGINEERING_GUIDELINES.md):\n  {}",
            violations.len(),
            violations.join("\n  ")
        );
    }

    #[test]
    fn capsule_slider_glyphs_stay_outside_kind_layer_for_text_policy() {
        use crate::state::{AppState, InspectorTab};
        use crate::ui::appearance::{AmbientLightingMode, SliderStyle};
        use crate::workspace_state::ActiveInspectorPanel;
        use rune::compose::is_glyph;
        use rune::render::{KIND_LAYER, KIND_LAYER_END};
        use rune::{Env, Runtime};

        let mut app = AppState::default();
        app.appearance.ambient_lighting = AmbientLightingMode::Studio;
        app.appearance.slider_style = SliderStyle::Capsule;
        app.active_tab = InspectorTab::Light;
        app.workspace.active_panel = ActiveInspectorPanel::BuiltIn(InspectorTab::Light);
        app.tone_open = true;
        app.recipe.exposure = 1.25;

        let scale = 2.0_f32;
        let mut rt = Runtime::new(app, crate::view, (1440.0, 900.0), Env::new(true, scale));
        rt.track_marks = true;
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let exp_rect = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("sl-exposure"))
            .expect("sl-exposure capsule slider")
            .rect;
        let exp_dev = [
            exp_rect[0] * scale,
            exp_rect[1] * scale,
            exp_rect[2] * scale,
            exp_rect[3] * scale,
        ];

        let mut layer_depth = 0u32;
        let mut top_level_glyphs = 0usize;
        let mut layered_glyphs = 0usize;
        for ins in &rt.instances {
            let kind = ins.params[1];
            if kind == KIND_LAYER {
                layer_depth += 1;
                continue;
            }
            if kind == KIND_LAYER_END {
                layer_depth = layer_depth.saturating_sub(1);
                continue;
            }
            if is_glyph(ins) && rects_overlap(ins.rect, exp_dev) {
                if layer_depth == 0 {
                    top_level_glyphs += 1;
                } else {
                    layered_glyphs += 1;
                }
            }
        }

        assert!(
            top_level_glyphs > 0,
            "expected capsule slider glyphs in top-level text_ui stream"
        );
        assert_eq!(
            layered_glyphs, 0,
            "capsule slider glyphs must stay outside Kind::Layer so TextPolicy & TextLinearizePipeline apply"
        );
    }
}
