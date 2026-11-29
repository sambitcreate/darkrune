//! Live graded photograph emitter & directional light extractor for `rune-light`.
//!
//! Samples a compact `24×16` grid of the active [`LinearImage`] through the exact geometry
//! transform (`flip_h`, `flip_v`, `rotate_90`, `straighten_deg`, `crop`, `keystone`) and
//! [`CompiledRecipe`] color grade, then synthesizes spatially anchored directional
//! [`rune_light::Light`]s (upper-right, lower-right, top, bottom, and global hotspot)
//! with smooth 120 Hz temporal damping so UI bevels, specular rims, and soft shadows
//! physically respond whenever photos are switched, flipped, cropped, or graded.

use std::hash::{DefaultHasher, Hash, Hasher};

use rune_editor_core::{
    CompiledRecipe, DevelopRecipe, InspectorSide, ViewportCamera, filmic_tonemap,
};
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

/// Complete 7-region lighting signature extracted from the active graded photograph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhotoLightSignature {
    /// Left-edge upper half (`u ∈ [0.0, 0.45], v ∈ [0.0, 0.56]`) -> upper left-inspector cards.
    pub left_upper: RegionEmitter,
    /// Left-edge lower half (`u ∈ [0.0, 0.45], v ∈ [0.44, 1.0]`) -> lower left-inspector cards.
    pub left_lower: RegionEmitter,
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

/// Computes a fast deterministic hash covering every color, tone, curve, geometry,
/// and profile field that affects the photo's emitted light (excluding transient viewer
/// overlays like mask overlay mode or soft-proof gamut indicators).
pub fn grade_fingerprint(recipe: &DevelopRecipe, uniforms: &DevelopUniforms) -> u64 {
    let mut h = DefaultHasher::new();
    let bytes = bytemuck::bytes_of(uniforms);
    // tone_a..color_fx + shadows/mid/highlights/hsl/detail/atmosphere/levels/bw/geo_crop/geo_xform
    let start = std::mem::offset_of!(DevelopUniforms, tone_a);
    let overlay_start = std::mem::offset_of!(DevelopUniforms, overlay_flags);
    let master_start = std::mem::offset_of!(DevelopUniforms, master_wheel);
    let vp_extra_start = std::mem::offset_of!(DevelopUniforms, viewport_extra);
    let film_neg_start = std::mem::offset_of!(DevelopUniforms, film_neg_a);
    let soft_proof_start = std::mem::offset_of!(DevelopUniforms, soft_proof);
    bytes[start..overlay_start].hash(&mut h);
    bytes[master_start..vp_extra_start].hash(&mut h);
    bytes[film_neg_start..soft_proof_start].hash(&mut h);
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

#[derive(Default)]
struct RegionAccum {
    sum_rgb: [f32; 3],
    sum_w: f32,
    sum_u: f32,
    sum_v: f32,
    sum_luma: f32,
    max_luma: f32,
    count: f32,
}

#[inline]
fn normalize_emitter_color(mean_rgb: [f32; 3], sat_boost: f32) -> [f32; 3] {
    let y_rgb = luma709(mean_rgb);
    let boosted = [
        (y_rgb + (mean_rgb[0] - y_rgb) * sat_boost).max(0.0),
        (y_rgb + (mean_rgb[1] - y_rgb) * sat_boost).max(0.0),
        (y_rgb + (mean_rgb[2] - y_rgb) * sat_boost).max(0.0),
    ];
    let peak = boosted[0].max(boosted[1]).max(boosted[2]);
    if peak > 1e-5 {
        [boosted[0] / peak, boosted[1] / peak, boosted[2] / peak]
    } else {
        [1.0, 1.0, 1.0]
    }
}

impl RegionAccum {
    #[inline]
    fn push(&mut self, fx: f32, fy: f32, rgb: [f32; 3], y: f32, w: f32) {
        self.sum_rgb[0] += rgb[0] * w;
        self.sum_rgb[1] += rgb[1] * w;
        self.sum_rgb[2] += rgb[2] * w;
        self.sum_u += fx * w;
        self.sum_v += fy * w;
        self.sum_w += w;
        self.sum_luma += y;
        self.max_luma = self.max_luma.max(y);
        self.count += 1.0;
    }

    fn finish(self, anchor_u: Option<f32>, anchor_v: Option<f32>) -> RegionEmitter {
        if self.count <= 0.0 || self.sum_w <= 1e-6 {
            return RegionEmitter::default();
        }
        let mean_rgb = [
            self.sum_rgb[0] / self.sum_w,
            self.sum_rgb[1] / self.sum_w,
            self.sum_rgb[2] / self.sum_w,
        ];
        let mean_luma = self.sum_luma / self.count;
        let eff_luma = mean_luma * 0.62 + self.max_luma * 0.38;

        RegionEmitter {
            uv: [
                anchor_u.unwrap_or((self.sum_u / self.sum_w).clamp(0.06, 0.94)),
                anchor_v.unwrap_or((self.sum_v / self.sum_w).clamp(0.06, 0.94)),
            ],
            color: normalize_emitter_color(mean_rgb, 1.32),
            luminance: eff_luma,
        }
    }
}

/// Evaluates a `24×16` grid of the live graded & geometry-transformed photograph in a single
/// pass and extracts 5 spatially accurate directional [`RegionEmitter`]s.
pub fn extract_photo_light_signature(
    image: &LinearImage,
    recipe: &DevelopRecipe,
    camera: &ViewportCamera,
) -> PhotoLightSignature {
    let compiled = CompiledRecipe::from_recipe(recipe);
    extract_photo_light_signature_compiled(image, recipe, &compiled, camera)
}

/// Zero-recompilation variant reusing `AppState.compiled_recipe` during 120 Hz drags.
pub fn extract_photo_light_signature_compiled(
    image: &LinearImage,
    recipe: &DevelopRecipe,
    compiled: &CompiledRecipe,
    camera: &ViewportCamera,
) -> PhotoLightSignature {
    let src_w = image.width.max(1);
    let src_h = image.height.max(1);
    let lens_zoom = recipe.lens.hide_distorted_zoom(src_w, src_h);

    let mut left_upper = RegionAccum::default();
    let mut left_lower = RegionAccum::default();
    let mut right_upper = RegionAccum::default();
    let mut right_lower = RegionAccum::default();
    let mut top_edge = RegionAccum::default();
    let mut bottom_edge = RegionAccum::default();
    let mut hot_u = 0.0_f32;
    let mut hot_v = 0.0_f32;
    let mut hot_rgb = [0.0_f32; 3];
    let mut hot_w = 0.0_f32;
    let mut global_luma_sum = 0.0_f32;
    let mut global_max = 0.0_f32;

    for row in 0..GRID_ROWS {
        let fy = (row as f32 + 0.5) / GRID_ROWS as f32;
        let in_ru = fy <= 0.56;
        let in_rl = fy >= 0.44;
        let in_top = fy <= 0.34;
        let in_bot = fy >= 0.66;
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
                let g = if is_before {
                    filmic_tonemap(src)
                } else {
                    compiled.evaluate_pixel_linear(src)
                };
                [g[0].max(0.0), g[1].max(0.0), g[2].max(0.0)]
            } else {
                [0.0; 3]
            };

            let y = luma709(rgb);
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            let dc = max_c - min_c;

            // Regional weight computed once per cell across left, right, top, and bottom strips.
            let in_left = fx <= 0.45;
            let in_right = fx >= 0.55;
            if in_left || in_right || in_top || in_bot {
                let chroma = dc / max_c.max(0.04);
                let w = (0.04 + y.powf(1.30)) * (1.0 + chroma * 1.45);
                if in_left && in_ru {
                    left_upper.push(fx, fy, rgb, y, w);
                }
                if in_left && in_rl {
                    left_lower.push(fx, fy, rgb, y, w);
                }
                if in_right && in_ru {
                    right_upper.push(fx, fy, rgb, y, w);
                }
                if in_right && in_rl {
                    right_lower.push(fx, fy, rgb, y, w);
                }
                if in_top {
                    top_edge.push(fx, fy, rgb, y, w);
                }
                if in_bot {
                    bottom_edge.push(fx, fy, rgb, y, w);
                }
            }

            // Global focal hotspot accumulation in the same single pass.
            global_luma_sum += y;
            global_max = global_max.max(y);
            let hot_chroma = dc / max_c.max(0.05);
            let hw = (y.powf(2.4) + 1e-4) * (1.0 + hot_chroma * 1.2);
            hot_u += fx * hw;
            hot_v += fy * hw;
            hot_rgb[0] += rgb[0] * hw;
            hot_rgb[1] += rgb[1] * hw;
            hot_rgb[2] += rgb[2] * hw;
            hot_w += hw;
        }
    }

    let hotspot = if hot_w > 1e-6 {
        let mean = [hot_rgb[0] / hot_w, hot_rgb[1] / hot_w, hot_rgb[2] / hot_w];
        let global_mean = global_luma_sum / (GRID_COLS * GRID_ROWS) as f32;
        RegionEmitter {
            uv: [
                (hot_u / hot_w).clamp(0.08, 0.92),
                (hot_v / hot_w).clamp(0.08, 0.92),
            ],
            color: normalize_emitter_color(mean, 1.25),
            luminance: global_mean * 0.55 + global_max * 0.45,
        }
    } else {
        RegionEmitter::default()
    };

    PhotoLightSignature {
        left_upper: left_upper.finish(Some(0.04), None),
        left_lower: left_lower.finish(Some(0.04), None),
        right_upper: right_upper.finish(Some(0.96), None),
        right_lower: right_lower.finish(Some(0.96), None),
        top_edge: top_edge.finish(None, Some(0.05)),
        bottom_edge: bottom_edge.finish(None, Some(0.95)),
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
    /// When `compiled` is provided, reuses `AppState.compiled_recipe` with zero recompilation.
    #[allow(clippy::too_many_arguments)]
    pub fn update_compiled(
        &mut self,
        image_generation: u64,
        image: &LinearImage,
        recipe: &DevelopRecipe,
        compiled: Option<&CompiledRecipe>,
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
            self.target = match compiled {
                Some(c) => extract_photo_light_signature_compiled(image, recipe, c, camera),
                None => extract_photo_light_signature(image, recipe, camera),
            };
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
        mv |= damp_emitter(&mut self.current.left_upper, &self.target.left_upper, alpha);
        mv |= damp_emitter(&mut self.current.left_lower, &self.target.left_lower, alpha);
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

    #[cfg(test)]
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
        self.update_compiled(
            image_generation,
            image,
            recipe,
            None,
            camera,
            uniforms,
            dt,
            snap_instant,
        );
    }

    /// Synthesizes device-pixel [`rune_light::Light`] instances into a reusable buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn build_lights_into(
        &self,
        out: &mut Vec<Light>,
        photo_rect: [f32; 4],
        scale: f32,
        mode: AmbientLightingMode,
        dark: bool,
        filmstrip_visible: bool,
        inspector_side: InspectorSide,
    ) {
        out.clear();
        let gain = mode_light_gain(mode, dark);
        if gain <= 1e-4 {
            return;
        }
        let s = scale.max(0.5);
        let [px, py, pw, ph] = photo_rect;
        let sig = &self.current;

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

        let (upper_em, lower_em, edge_x) = match inspector_side {
            InspectorSide::Left => (sig.left_upper, sig.left_lower, px + pw * 0.08),
            InspectorSide::Right => (sig.right_upper, sig.right_lower, px + pw * 0.92),
        };

        // 1. Inspector-facing upper photo edge -> rakes across upper inspector cards.
        push_edge(
            out,
            upper_em,
            edge_x,
            py + ph * upper_em.uv[1],
            48.0,
            26.0,
            680.0,
            0.52,
            2.10,
        );

        // 2. Inspector-facing lower photo edge -> rakes across lower inspector cards & rail tiles.
        push_edge(
            out,
            lower_em,
            edge_x,
            py + ph * lower_em.uv[1],
            50.0,
            28.0,
            680.0,
            0.52,
            2.10,
        );

        // 3. Top photo edge -> glints across top toolbar pills (Zoom, Compare, Overlays, Export).
        push_edge(
            out,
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
                out,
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
    }
}

#[cfg(test)]
#[path = "photo_light_tests.rs"]
mod tests;
