//! Live graded photograph emitter & directional light extractor for `rune-light`.
//!
//! Samples a compact `24×16` grid of the active [`LinearImage`] through the exact geometry
//! transform (`flip_h`, `flip_v`, `rotate_90`, `straighten_deg`, `crop`, `keystone`) and
//! [`CompiledRecipe`] color grade, then synthesizes spatially anchored directional
//! [`rune_light::Light`]s (upper-right, lower-right, top, bottom, and global hotspot)
//! with smooth 120 Hz temporal damping so UI bevels, specular rims, and soft shadows
//! physically respond whenever photos are switched, flipped, cropped, or graded.

use std::hash::{DefaultHasher, Hash, Hasher};

use rune_editor_core::{CompiledRecipe, DevelopRecipe, ViewportCamera, filmic_tonemap};
use rune_editor_decode::LinearImage;
use rune_editor_engine::DevelopUniforms;
use rune_light::Light;

use crate::ui::appearance::AmbientLightingMode;
use crate::ui::lighting::mode_light_gain;

const GRID_COLS: usize = 24;
const GRID_ROWS: usize = 16;

/// One spatially anchored emitter extracted from a region of the live graded photograph,
/// stored in normalized frame coordinates (`u, v ∈ [0, 1]`) plus linear RGB & intensity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionEmitter {
    /// Normalized anchor inside the displayed photo frame `[0, 1] × [0, 1]`.
    pub uv: [f32; 2],
    /// Normalized chromatic linear RGB color (max channel <= 1.0).
    pub color: [f32; 3],
    /// Effective physical linear luminance driving intensity (`0.0..~2.5`).
    pub luminance: f32,
}

impl Default for RegionEmitter {
    fn default() -> Self {
        Self {
            uv: [0.5, 0.5],
            color: [1.0, 1.0, 1.0],
            luminance: 0.0,
        }
    }
}

/// Complete 5-region lighting signature extracted from the active graded photograph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhotoLightSignature {
    /// Right-edge upper half (`u ∈ [0.55, 1.0], v ∈ [0.0, 0.56]`) -> upper right-inspector cards.
    pub right_upper: RegionEmitter,
    /// Right-edge lower half (`u ∈ [0.55, 1.0], v ∈ [0.44, 1.0]`) -> lower right-inspector cards.
    pub right_lower: RegionEmitter,
    /// Top edge (`v ∈ [0.0, 0.34]`) -> top toolbar pills and segmented zoom control.
    pub top_edge: RegionEmitter,
    /// Bottom edge (`v ∈ [0.66, 1.0]`) -> bottom filmstrip thumbnail cards & status bar.
    pub bottom_edge: RegionEmitter,
    /// Global brightest/most vivid focal hotspot -> cohesive overarching key direction & shadows.
    pub hotspot: RegionEmitter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SignatureCacheKey {
    image_generation: u64,
    grade_hash: u64,
    show_original: bool,
    split_compare: bool,
    split_pos_bits: u32,
    crop_mode: bool,
}

#[inline]
fn luma709(rgb: [f32; 3]) -> f32 {
    (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).max(0.0)
}

#[inline]
fn sample_source_linear(image: &LinearImage, su: f32, sv: f32) -> [f32; 3] {
    let w = image.width as usize;
    let h = image.height as usize;
    if w == 0 || h == 0 || image.rgba16f.len() < w * h * 4 {
        return [0.0; 3];
    }
    let x = ((su * w as f32) as usize).min(w - 1);
    let y = ((sv * h as f32) as usize).min(h - 1);
    let base = (y * w + x) * 4;
    [
        image.rgba16f[base].to_f32(),
        image.rgba16f[base + 1].to_f32(),
        image.rgba16f[base + 2].to_f32(),
    ]
}

/// Computes a fast deterministic hash covering every color, tone, curve, geometry, layer,
/// and profile field that affects the photo's emitted light.
pub fn grade_fingerprint(recipe: &DevelopRecipe, uniforms: &DevelopUniforms) -> u64 {
    let mut h = DefaultHasher::new();
    // Hash uniforms starting right after `slot_rect`, `dims`, `camera` (3 * 16 = 48 bytes)
    // and excluding transient viewer overlays (`overlay_flags`, `viewport_extra`, `loupe_params`).
    let bytes = bytemuck::bytes_of(uniforms);
    // tone_a..color_fx + shadows/mid/highlights/hsl/detail/atmosphere/levels/bw/geo_crop/geo_xform
    let start = std::mem::offset_of!(DevelopUniforms, tone_a);
    let overlay_start = std::mem::offset_of!(DevelopUniforms, overlay_flags);
    let master_start = std::mem::offset_of!(DevelopUniforms, master_wheel);
    let vp_extra_start = std::mem::offset_of!(DevelopUniforms, viewport_extra);
    let mask_start = std::mem::offset_of!(DevelopUniforms, mask_overlay);
    bytes[start..overlay_start].hash(&mut h);
    bytes[master_start..vp_extra_start].hash(&mut h);
    bytes[mask_start..].hash(&mut h);
    // Include tone curve control points directly since the curve LUT lives in a texture.
    for pt in recipe
        .curves
        .rgb
        .iter()
        .chain(&recipe.curves.luma)
        .chain(&recipe.curves.red)
        .chain(&recipe.curves.green)
        .chain(&recipe.curves.blue)
    {
        pt[0].to_bits().hash(&mut h);
        pt[1].to_bits().hash(&mut h);
    }
    h.finish()
}

/// Evaluates a `24×16` grid of the live graded & geometry-transformed photograph and extracts
/// 5 spatially accurate directional [`RegionEmitter`]s.
pub fn extract_photo_light_signature(
    image: &LinearImage,
    recipe: &DevelopRecipe,
    camera: &ViewportCamera,
) -> PhotoLightSignature {
    let compiled = CompiledRecipe::from_recipe(recipe);
    let src_w = image.width.max(1);
    let src_h = image.height.max(1);
    let lens_zoom = recipe.lens.hide_distorted_zoom(src_w, src_h);

    let mut samples = [[0.0_f32; 3]; GRID_COLS * GRID_ROWS];
    let mut lumas = [0.0_f32; GRID_COLS * GRID_ROWS];

    for row in 0..GRID_ROWS {
        let fy = (row as f32 + 0.5) / GRID_ROWS as f32;
        for col in 0..GRID_COLS {
            let fx = (col as f32 + 0.5) / GRID_COLS as f32;
            let raw_uv = if camera.crop_mode {
                recipe
                    .geometry
                    .oriented_to_source_uv_unclamped(fx, fy, src_w, src_h)
            } else {
                recipe
                    .geometry
                    .cropped_to_source_uv_unclamped(fx, fy, src_w, src_h)
            };
            let is_before = camera.show_original || (camera.split_compare && fx < camera.split_pos);
            let sample_uv = if is_before {
                raw_uv
            } else {
                recipe
                    .lens
                    .distort_source_uv_with_zoom(raw_uv, lens_zoom, src_w, src_h)
            };

            let rgb = if (0.0..=1.0).contains(&sample_uv[0]) && (0.0..=1.0).contains(&sample_uv[1])
            {
                let src = sample_source_linear(image, sample_uv[0], sample_uv[1]);
                if is_before {
                    filmic_tonemap(src)
                } else {
                    compiled.evaluate_pixel_linear(src)
                }
            } else {
                [0.0; 3]
            };

            let idx = row * GRID_COLS + col;
            samples[idx] = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
            lumas[idx] = luma709(samples[idx]);
        }
    }

    let sample_region = |u_lo: f32,
                         u_hi: f32,
                         v_lo: f32,
                         v_hi: f32,
                         anchor_u: Option<f32>,
                         anchor_v: Option<f32>|
     -> RegionEmitter {
        let mut sum_rgb = [0.0_f32; 3];
        let mut sum_w = 0.0_f32;
        let mut sum_u = 0.0_f32;
        let mut sum_v = 0.0_f32;
        let mut sum_luma = 0.0_f32;
        let mut max_luma = 0.0_f32;
        let mut count = 0.0_f32;

        for row in 0..GRID_ROWS {
            let fy = (row as f32 + 0.5) / GRID_ROWS as f32;
            if fy < v_lo || fy > v_hi {
                continue;
            }
            for col in 0..GRID_COLS {
                let fx = (col as f32 + 0.5) / GRID_COLS as f32;
                if fx < u_lo || fx > u_hi {
                    continue;
                }
                let idx = row * GRID_COLS + col;
                let rgb = samples[idx];
                let y = lumas[idx];
                let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
                let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
                let chroma = (max_c - min_c) / max_c.max(0.04);

                // Bright and vivid regions drive the emitted light color & spatial centroid.
                let w = (0.04 + y.powf(1.30)) * (1.0 + chroma * 1.45);
                sum_rgb[0] += rgb[0] * w;
                sum_rgb[1] += rgb[1] * w;
                sum_rgb[2] += rgb[2] * w;
                sum_u += fx * w;
                sum_v += fy * w;
                sum_w += w;
                sum_luma += y;
                max_luma = max_luma.max(y);
                count += 1.0;
            }
        }

        if count <= 0.0 || sum_w <= 1e-6 {
            return RegionEmitter::default();
        }

        let mean_rgb = [sum_rgb[0] / sum_w, sum_rgb[1] / sum_w, sum_rgb[2] / sum_w];
        let mean_luma = sum_luma / count;
        // Blend regional average with peak brightness so specular highlights / neon accents read.
        let eff_luma = mean_luma * 0.62 + max_luma * 0.38;

        // Gentle chromaticity boost around mean luminance (strictly preserves neutral B&W!).
        let y_rgb = luma709(mean_rgb);
        let boosted = [
            (y_rgb + (mean_rgb[0] - y_rgb) * 1.32).max(0.0),
            (y_rgb + (mean_rgb[1] - y_rgb) * 1.32).max(0.0),
            (y_rgb + (mean_rgb[2] - y_rgb) * 1.32).max(0.0),
        ];
        let peak = boosted[0].max(boosted[1]).max(boosted[2]);
        let color = if peak > 1e-5 {
            [boosted[0] / peak, boosted[1] / peak, boosted[2] / peak]
        } else {
            [1.0, 1.0, 1.0]
        };

        let u = anchor_u.unwrap_or((sum_u / sum_w).clamp(0.06, 0.94));
        let v = anchor_v.unwrap_or((sum_v / sum_w).clamp(0.06, 0.94));
        RegionEmitter {
            uv: [u, v],
            color,
            luminance: eff_luma,
        }
    };

    // Upper-right & lower-right strips face the right inspector cards.
    let right_upper = sample_region(0.55, 1.0, 0.0, 0.56, Some(0.96), None);
    let right_lower = sample_region(0.55, 1.0, 0.44, 1.0, Some(0.96), None);
    // Top & bottom strips face the toolbar and filmstrip.
    let top_edge = sample_region(0.0, 1.0, 0.0, 0.34, None, Some(0.05));
    let bottom_edge = sample_region(0.0, 1.0, 0.66, 1.0, None, Some(0.95));

    // Global dominant focal hotspot weighted heavily toward bright luminous/colorful areas.
    let mut hot_u = 0.0_f32;
    let mut hot_v = 0.0_f32;
    let mut hot_rgb = [0.0_f32; 3];
    let mut hot_w = 0.0_f32;
    let mut global_luma_sum = 0.0_f32;
    let mut global_max = 0.0_f32;
    for row in 0..GRID_ROWS {
        let fy = (row as f32 + 0.5) / GRID_ROWS as f32;
        for col in 0..GRID_COLS {
            let fx = (col as f32 + 0.5) / GRID_COLS as f32;
            let idx = row * GRID_COLS + col;
            let rgb = samples[idx];
            let y = lumas[idx];
            global_luma_sum += y;
            global_max = global_max.max(y);
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            let chroma = (max_c - min_c) / max_c.max(0.05);
            let w = (y.powf(2.4) + 1e-4) * (1.0 + chroma * 1.2);
            hot_u += fx * w;
            hot_v += fy * w;
            hot_rgb[0] += rgb[0] * w;
            hot_rgb[1] += rgb[1] * w;
            hot_rgb[2] += rgb[2] * w;
            hot_w += w;
        }
    }
    let hotspot = if hot_w > 1e-6 {
        let mean = [hot_rgb[0] / hot_w, hot_rgb[1] / hot_w, hot_rgb[2] / hot_w];
        let y_rgb = luma709(mean);
        let boosted = [
            (y_rgb + (mean[0] - y_rgb) * 1.25).max(0.0),
            (y_rgb + (mean[1] - y_rgb) * 1.25).max(0.0),
            (y_rgb + (mean[2] - y_rgb) * 1.25).max(0.0),
        ];
        let peak = boosted[0].max(boosted[1]).max(boosted[2]);
        let color = if peak > 1e-5 {
            [boosted[0] / peak, boosted[1] / peak, boosted[2] / peak]
        } else {
            [1.0, 1.0, 1.0]
        };
        let global_mean = global_luma_sum / (GRID_COLS * GRID_ROWS) as f32;
        RegionEmitter {
            uv: [
                (hot_u / hot_w).clamp(0.08, 0.92),
                (hot_v / hot_w).clamp(0.08, 0.92),
            ],
            color,
            luminance: global_mean * 0.55 + global_max * 0.45,
        }
    } else {
        RegionEmitter::default()
    };

    PhotoLightSignature {
        right_upper,
        right_lower,
        top_edge,
        bottom_edge,
        hotspot,
    }
}

/// Converts perceptual regional luminance to a smooth physical light intensity that fades
/// cleanly to zero on pitch-black images while staying balanced on high-key photos.
#[inline]
fn emitter_intensity(luma: f32, base_scale: f32, mode_gain: f32) -> f32 {
    let dark_gate = (luma / 0.015).clamp(0.0, 1.0);
    let curved = (0.24 + 1.85 * luma.max(0.0).powf(0.58)).min(2.65);
    dark_gate * curved * base_scale * mode_gain
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn damp_emitter(cur: &mut RegionEmitter, target: &RegionEmitter, alpha: f32) -> bool {
    let mut moving = false;
    let step = |c: &mut f32, tgt: f32, eps: f32, mv: &mut bool| {
        if (*c - tgt).abs() > eps {
            *c = lerp(*c, tgt, alpha);
            if (*c - tgt).abs() <= eps {
                *c = tgt;
            } else {
                *mv = true;
            }
        } else {
            *c = tgt;
        }
    };
    step(&mut cur.uv[0], target.uv[0], 0.0015, &mut moving);
    step(&mut cur.uv[1], target.uv[1], 0.0015, &mut moving);
    step(&mut cur.color[0], target.color[0], 0.002, &mut moving);
    step(&mut cur.color[1], target.color[1], 0.002, &mut moving);
    step(&mut cur.color[2], target.color[2], 0.002, &mut moving);
    step(&mut cur.luminance, target.luminance, 0.002, &mut moving);
    moving
}

/// Cached, smoothly-damped directional light rig owned by [`crate::compositor::DarkroomCompositor`].
#[derive(Default)]
pub struct PhotoLightRig {
    cache_key: Option<SignatureCacheKey>,
    target: PhotoLightSignature,
    current: PhotoLightSignature,
    initialized: bool,
    animating: bool,
}

impl PhotoLightRig {
    /// Returns `true` while smooth transitions (after flips, edits, or photo switches) are still
    /// converging so Rune keeps the 120 Hz display link awake until settled.
    #[inline]
    pub fn animating(&self) -> bool {
        self.animating
    }

    /// Resets smoothing state (e.g., when switching modes or recreating GPU state).
    pub fn reset(&mut self) {
        self.initialized = false;
        self.animating = false;
    }

    /// Updates cached signature when image/grade/geometry changes and advances smooth damping.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        image_generation: u64,
        image: &LinearImage,
        recipe: &DevelopRecipe,
        camera: &ViewportCamera,
        uniforms: &DevelopUniforms,
        dt: f64,
        snap_instant: bool,
    ) {
        let key = SignatureCacheKey {
            image_generation,
            grade_hash: grade_fingerprint(recipe, uniforms),
            show_original: camera.show_original,
            split_compare: camera.split_compare,
            split_pos_bits: if camera.split_compare {
                camera.split_pos.to_bits()
            } else {
                0
            },
            crop_mode: camera.crop_mode,
        };

        if self.cache_key != Some(key) {
            self.target = extract_photo_light_signature(image, recipe, camera);
            self.cache_key = Some(key);
        }

        if snap_instant || !self.initialized || dt <= 0.0 {
            self.current = self.target;
            self.initialized = true;
            self.animating = false;
            return;
        }

        // Crisp 120 Hz exponential ease (tau = 0.085 s -> settles cleanly in ~280 ms).
        let dt_clamped = (dt as f32).clamp(0.001, 0.10);
        let alpha = 1.0 - (-dt_clamped / 0.085).exp();

        let mut mv = false;
        mv |= damp_emitter(
            &mut self.current.right_upper,
            &self.target.right_upper,
            alpha,
        );
        mv |= damp_emitter(
            &mut self.current.right_lower,
            &self.target.right_lower,
            alpha,
        );
        mv |= damp_emitter(&mut self.current.top_edge, &self.target.top_edge, alpha);
        mv |= damp_emitter(
            &mut self.current.bottom_edge,
            &self.target.bottom_edge,
            alpha,
        );
        mv |= damp_emitter(&mut self.current.hotspot, &self.target.hotspot, alpha);
        self.animating = mv;
    }

    /// Synthesizes device-pixel [`rune_light::Light`] instances anchored to `photo_rect`.
    pub fn build_lights(
        &self,
        photo_rect: [f32; 4],
        scale: f32,
        mode: AmbientLightingMode,
        dark: bool,
        filmstrip_visible: bool,
    ) -> Vec<Light> {
        let gain = mode_light_gain(mode, dark);
        if gain <= 1e-4 {
            return Vec::new();
        }
        let s = scale.max(0.5);
        let [px, py, pw, ph] = photo_rect;
        let sig = &self.current;
        let mut out = Vec::with_capacity(5);

        let push_edge = |out: &mut Vec<Light>,
                         em: RegionEmitter,
                         x_pos: f32,
                         y_pos: f32,
                         z_pt: f32,
                         radius_pt: f32,
                         range_pt: f32,
                         base_scale: f32,
                         spec: f32| {
            let inten = emitter_intensity(em.luminance, base_scale, gain);
            if inten > 1e-4 {
                out.push(
                    Light::point(x_pos, y_pos, z_pt * s)
                        .color(em.color)
                        .intensity(inten)
                        .radius(radius_pt * s)
                        .range(range_pt * s)
                        .specular(spec)
                        .softness(1.35),
                );
            }
        };

        // 1. Upper-right photo edge -> rakes across Histogram, Base & WB inspector cards.
        push_edge(
            &mut out,
            sig.right_upper,
            px + pw * 0.92,
            py + ph * sig.right_upper.uv[1],
            48.0,
            26.0,
            680.0,
            0.52,
            2.10,
        );

        // 2. Lower-right photo edge -> rakes across Tone, Curves, Color Wheels & lower rail tiles.
        push_edge(
            &mut out,
            sig.right_lower,
            px + pw * 0.92,
            py + ph * sig.right_lower.uv[1],
            50.0,
            28.0,
            680.0,
            0.52,
            2.10,
        );

        // 3. Top photo edge -> glints across top toolbar pills (Zoom, Compare, Overlays, Export).
        push_edge(
            &mut out,
            sig.top_edge,
            px + pw * sig.top_edge.uv[0],
            py + ph * 0.10,
            44.0,
            28.0,
            560.0,
            0.38,
            1.85,
        );

        // 4. Bottom photo edge -> lights filmstrip thumbnail cards & status bar when open.
        if filmstrip_visible {
            push_edge(
                &mut out,
                sig.bottom_edge,
                px + pw * sig.bottom_edge.uv[0],
                py + ph * 0.90,
                44.0,
                28.0,
                560.0,
                0.38,
                1.75,
            );
        }

        // 5. Global focal hotspot -> soft elevated studio key light unifying cast shadows across
        //    the entire frame so flipping/rotating shifts directional highlights unmistakably.
        let hot_inten = emitter_intensity(sig.hotspot.luminance, 0.36, gain);
        if hot_inten > 1e-4 {
            out.push(
                Light::point(
                    px + pw * sig.hotspot.uv[0],
                    py + ph * sig.hotspot.uv[1],
                    118.0 * s,
                )
                .color(sig.hotspot.color)
                .intensity(hot_inten)
                .radius(64.0 * s)
                .range(1350.0 * s)
                .specular(1.45)
                .softness(1.45),
            );
        }

        // Ensure an ambient-only pass still runs cleanly even on a pitch-black frame.
        if out.is_empty() {
            out.push(Light::point(px + pw * 0.5, py + ph * 0.5, 120.0 * s).intensity(0.0));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;

    /// Builds a synthetic 4-quadrant test linear image:
    /// - Top-left: warm amber-orange
    /// - Top-right: cool cyan-blue
    /// - Bottom-left: emerald green
    /// - Bottom-right: deep magenta-red
    fn quadrant_image() -> LinearImage {
        let (w, h) = (32u32, 32u32);
        let mut rgba16f = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let rgb = match (x < w / 2, y < h / 2) {
                    (true, true) => [0.95_f32, 0.42, 0.06], // Top-left: warm orange
                    (false, true) => [0.06_f32, 0.48, 0.95], // Top-right: cool blue
                    (true, false) => [0.08_f32, 0.85, 0.25], // Bottom-left: green
                    (false, false) => [0.90_f32, 0.10, 0.55], // Bottom-right: magenta
                };
                rgba16f.push(f16::from_f32(rgb[0]));
                rgba16f.push(f16::from_f32(rgb[1]));
                rgba16f.push(f16::from_f32(rgb[2]));
                rgba16f.push(f16::from_f32(1.0));
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba16f,
            histogram_proxy: Vec::new(),
            display_name: "quadrants.raw".to_owned(),
            source_path: None,
            format_label: "TEST".to_owned(),
            exif: None,
            camera_calibration: None,
        }
    }

    #[test]
    fn flip_horizontal_and_vertical_swap_emitted_light_colors() {
        let img = quadrant_image();
        let cam = ViewportCamera::default();

        let base_sig = extract_photo_light_signature(&img, &DevelopRecipe::default(), &cam);
        // Unflipped: top-right is cool blue (B > R), bottom-right is magenta (R > G).
        assert!(
            base_sig.right_upper.color[2] > base_sig.right_upper.color[0],
            "unflipped upper-right should be cool blue: {:?}",
            base_sig.right_upper.color
        );
        assert!(
            base_sig.right_lower.color[0] > base_sig.right_lower.color[1],
            "unflipped lower-right should be magenta: {:?}",
            base_sig.right_lower.color
        );

        // Flip horizontal: top-left warm orange moves to top-right!
        let mut flipped_h = DevelopRecipe::default();
        flipped_h.geometry.flip_h = true;
        let h_sig = extract_photo_light_signature(&img, &flipped_h, &cam);
        assert!(
            h_sig.right_upper.color[0] > h_sig.right_upper.color[2],
            "flip_h upper-right should now be warm orange: {:?}",
            h_sig.right_upper.color
        );
        // Bottom-left emerald green moves to bottom-right!
        assert!(
            h_sig.right_lower.color[1] > h_sig.right_lower.color[0],
            "flip_h lower-right should now be green: {:?}",
            h_sig.right_lower.color
        );

        // Flip vertical: bottom-right magenta moves to upper-right, top-right blue moves to lower-right!
        let mut flipped_v = DevelopRecipe::default();
        flipped_v.geometry.flip_v = true;
        let v_sig = extract_photo_light_signature(&img, &flipped_v, &cam);
        assert!(
            v_sig.right_upper.color[0] > v_sig.right_upper.color[1],
            "flip_v upper-right should now be magenta: {:?}",
            v_sig.right_upper.color
        );
        assert!(
            v_sig.right_lower.color[2] > v_sig.right_lower.color[0],
            "flip_v lower-right should now be cool blue: {:?}",
            v_sig.right_lower.color
        );
    }

    #[test]
    fn exposure_and_white_balance_drive_intensity_and_chroma() {
        let mut img = quadrant_image();
        // Neutral mid-gray image so WB & exposure shifts are crystal clear.
        for px in img.rgba16f.as_chunks_mut::<4>().0 {
            px[0] = f16::from_f32(0.18);
            px[1] = f16::from_f32(0.18);
            px[2] = f16::from_f32(0.18);
            px[3] = f16::from_f32(1.0);
        }
        let cam = ViewportCamera::default();

        let dark_r = DevelopRecipe {
            exposure: -2.0,
            ..Default::default()
        };
        let bright_r = DevelopRecipe {
            exposure: 1.5,
            ..Default::default()
        };

        let dark_sig = extract_photo_light_signature(&img, &dark_r, &cam);
        let bright_sig = extract_photo_light_signature(&img, &bright_r, &cam);
        assert!(
            bright_sig.right_upper.luminance > dark_sig.right_upper.luminance * 2.5,
            "exposure boost must increase emitted luminance"
        );

        let warm_r = DevelopRecipe {
            temperature: 0.85,
            ..Default::default()
        };
        let cool_r = DevelopRecipe {
            temperature: -0.85,
            ..Default::default()
        };

        let warm_sig = extract_photo_light_signature(&img, &warm_r, &cam);
        let cool_sig = extract_photo_light_signature(&img, &cool_r, &cam);
        assert!(
            warm_sig.right_upper.color[0] > warm_sig.right_upper.color[2],
            "warm WB should emit warm red-biased light: {:?}",
            warm_sig.right_upper.color
        );
        assert!(
            cool_sig.right_upper.color[2] > cool_sig.right_upper.color[0],
            "cool WB should emit cool blue-biased light: {:?}",
            cool_sig.right_upper.color
        );

        // Black & White mode must emit strictly neutral achromatic light.
        let mut bw_r = DevelopRecipe::default();
        bw_r.bw.enabled = true;
        let bw_sig = extract_photo_light_signature(&img, &bw_r, &cam);
        assert!((bw_sig.right_upper.color[0] - bw_sig.right_upper.color[1]).abs() < 0.02);
        assert!((bw_sig.right_upper.color[1] - bw_sig.right_upper.color[2]).abs() < 0.02);
    }

    #[test]
    fn smooth_rig_animates_then_settles_and_snaps_when_headless() {
        let img = quadrant_image();
        let cam = ViewportCamera::default();
        let mut r1 = DevelopRecipe::default();
        let u1 = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &r1, false);
        let mut rig = PhotoLightRig::default();

        // First frame snaps immediately and is not animating.
        rig.update(1, &img, &r1, &cam, &u1, 0.016, false);
        assert!(!rig.animating());

        // Flip H interactively -> rig animates smoothly and converges to settled.
        r1.geometry.flip_h = true;
        let u2 = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &r1, false);
        rig.update(1, &img, &r1, &cam, &u2, 0.016, false);
        assert!(rig.animating(), "flip_h should trigger smooth light sweep");

        for _ in 0..80 {
            rig.update(1, &img, &r1, &cam, &u2, 0.016, false);
        }
        assert!(!rig.animating(), "rig should settle cleanly after ~1.2s");

        // Headless snap settles in 1 frame with zero animation.
        r1.geometry.flip_h = false;
        let u3 = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &r1, false);
        rig.update(1, &img, &r1, &cam, &u3, 0.016, true);
        assert!(!rig.animating());
    }
}
