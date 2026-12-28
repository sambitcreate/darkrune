//! Multi-pass GPU Creative Pipeline:
//! - Pass 1: Cached Base Develop HDR (`fs_develop_hdr` in `shaders/develop.wgsl`)
//! - Pass 2: Conditional 7-Level Spatial Pyramid & Pre-Tonemap Linear Optics (`shaders/creative_spatial.wgsl`)
//! - Pass 3: Ordered Post-Tonemap Creative Stack & Viewer Compositor (`shaders/creative_compose.wgsl`)

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use darkrune_core::creative::{
    CreativeLayer, CreativeLayerKind, CreativeStage, MAX_CREATIVE_LAYERS, MAX_GRADIENT_MAP_STOPS,
    MAX_TEXTURE_PASSES, TexturePassSpec, TextureStackMode,
};
use darkrune_core::creative_math::{
    BLOOM_KNEE, HALATION_KNEE, LENS_BLUR_LEVELS, LENS_BLUR_MAX_SIGMA, SPATIAL_PYRAMID_LEVELS,
    SUBSTRATE_PASS_SCALES, SpatialPyramidSpec, TexturePattern, derive_seed_u32,
    derive_texture_pattern, dispersion_fixed_dir, halation_extract_tint,
    resolve_texture_stack_passes, spatial_glow_level_weights, texture_tint_multiplier,
};
use darkrune_core::{
    BUILTIN_TEXTURE_SIZE, DevelopRecipe, LAYER_MASK_TILE_SIZE, LayerMaskItem, MAX_MASKS_PER_LAYER,
    MaskShape, MippedTexture, PROFILE_LUT_SIZE, ProfileLut3D, TextureBank, canonical_profile_id,
    evaluate_spatial_mask_shape, resolve_profile_lut,
};
use half::f16;

use crate::DevelopUniforms;

pub(crate) const CREATIVE_SPATIAL_WGSL: &str =
    include_str!("../../../shaders/creative_spatial.wgsl");
pub(crate) const CREATIVE_COMPOSE_WGSL: &str =
    include_str!("../../../shaders/creative_compose.wgsl");

const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const CREATIVE_MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const FIT_HDR_MAX_EDGE: u32 = 2560;
const ZOOM_HDR_MAX_EDGE: u32 = 6144;
const HDR_SIZE_BUCKET: u32 = 128;
/// Minimum ratio (`0.75`, i.e. within 25% slack) before shrinking an existing HDR target during
/// interactive zoom/resize so pinch-zoom never thrashes Pass 1+2 on every 128px bucket step.
const ZOOM_HYSTERESIS_MIN_RATIO: f32 = 0.75;
/// Headroom multiplier when growing an active zoomed HDR target so continuous pinch-in crosses
/// far fewer reallocation boundaries.
const ZOOM_GROW_HEADROOM: f32 = 1.25;
const MAX_CREATIVE_LUT_SLOTS: usize = 4;
/// Worst case per layer: extract + downsample chain + upsample chain + apply.
const MAX_SPATIAL_STEPS: usize = MAX_CREATIVE_LAYERS * (2 * SPATIAL_PYRAMID_LEVELS);
const NO_TEX_SLOT: u32 = 0xFFFF_FFFF;

/// Returns `true` if `recipe` contains at least one enabled creative layer that can affect output.
pub fn has_active_creative_layers(recipe: &DevelopRecipe) -> bool {
    recipe
        .creative_layers
        .iter()
        .take(MAX_CREATIVE_LAYERS)
        .any(|l| {
            l.enabled
                && l.opacity.is_finite()
                && l.opacity > 1e-5
                && (l.stage() == CreativeStage::PreTonemapLinear
                    || (l.fill_opacity.is_finite() && l.fill_opacity > 1e-5))
        })
}

fn hash_f32<H: Hasher>(v: f32, h: &mut H) {
    v.to_bits().hash(h);
}

fn hash_f32_slice<H: Hasher>(vals: &[f32], h: &mut H) {
    for &v in vals {
        v.to_bits().hash(h);
    }
}

fn hash_mask_items<H: Hasher>(masks: &[LayerMaskItem], h: &mut H) {
    masks.len().hash(h);
    for m in masks {
        m.enabled.hash(h);
        m.op.hash(h);
        m.inverted.hash(h);
        hash_f32(m.feather, h);
        match &m.shape {
            MaskShape::Filled => 0u8.hash(h),
            MaskShape::LinearGradient {
                start,
                end,
                feather,
            } => {
                1u8.hash(h);
                hash_f32_slice(start, h);
                hash_f32_slice(end, h);
                hash_f32(*feather, h);
            }
            MaskShape::RadialGradient {
                center,
                radius,
                angle_deg,
                feather,
            } => {
                2u8.hash(h);
                hash_f32_slice(center, h);
                hash_f32_slice(radius, h);
                hash_f32(*angle_deg, h);
                hash_f32(*feather, h);
            }
            MaskShape::LumaRange {
                low,
                high,
                low_falloff,
                high_falloff,
            } => {
                3u8.hash(h);
                hash_f32(*low, h);
                hash_f32(*high, h);
                hash_f32(*low_falloff, h);
                hash_f32(*high_falloff, h);
            }
            MaskShape::BrushStrokes { strokes } => {
                4u8.hash(h);
                strokes.len().hash(h);
                for d in strokes {
                    hash_f32(d.x, h);
                    hash_f32(d.y, h);
                    hash_f32(d.radius, h);
                    hash_f32(d.hardness, h);
                    hash_f32(d.opacity, h);
                    d.erase.hash(h);
                }
            }
            MaskShape::RasterMask {
                width,
                height,
                data_b64,
            } => {
                5u8.hash(h);
                hash_raster_b64(*width, *height, data_b64, h);
            }
        }
    }
}

/// Content fingerprint of a raster mask. Reads every byte, so an edit anywhere in the mask is seen;
/// the word-at-a-time mix keeps a full-size mask cheap enough to check on each drawn frame.
fn hash_raster_b64<H: Hasher>(width: u32, height: u32, data_b64: &str, h: &mut H) {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    width.hash(h);
    height.hash(h);
    let bytes = data_b64.as_bytes();
    bytes.len().hash(h);
    let mut lanes = [K, !K, K.rotate_left(17), K.rotate_left(41)];
    let (words, tail) = bytes.as_chunks::<8>();
    for (i, word) in words.iter().enumerate() {
        let lane = &mut lanes[i % 4];
        *lane = (*lane ^ u64::from_le_bytes(*word))
            .wrapping_mul(K)
            .rotate_left(29);
    }
    lanes.hash(h);
    tail.hash(h);
}

fn hash_creative_layer<H: Hasher>(layer: &CreativeLayer, h: &mut H) {
    layer.enabled.hash(h);
    hash_f32(layer.opacity, h);
    hash_f32(layer.fill_opacity, h);
    layer.blend_mode.hash(h);
    if let Some(bif) = layer.blend_if_underlying {
        1u8.hash(h);
        hash_f32(bif.black_lo, h);
        hash_f32(bif.black_hi, h);
        hash_f32(bif.white_lo, h);
        hash_f32(bif.white_hi, h);
    } else {
        0u8.hash(h);
    }
    layer.seed.hash(h);
    layer.mask_inverted.hash(h);
    hash_mask_items(&layer.masks, h);

    match &layer.kind {
        CreativeLayerKind::Halation {
            amount,
            threshold,
            radius,
            scatter,
            red_shift,
            tint,
        } => {
            0u8.hash(h);
            hash_f32_slice(&[*amount, *threshold, *radius, *scatter, *red_shift], h);
            hash_f32_slice(tint, h);
        }
        CreativeLayerKind::Bloom {
            amount,
            threshold,
            radius,
            warmth,
            contrast_preserve,
        } => {
            1u8.hash(h);
            hash_f32_slice(
                &[*amount, *threshold, *radius, *warmth, *contrast_preserve],
                h,
            );
        }
        CreativeLayerKind::LensBlur {
            amount,
            focus_center,
            focus_radius,
            feather,
            tilt_deg,
            linear_band,
        } => {
            2u8.hash(h);
            hash_f32_slice(
                &[
                    *amount,
                    focus_center[0],
                    focus_center[1],
                    *focus_radius,
                    *feather,
                    *tilt_deg,
                ],
                h,
            );
            linear_band.hash(h);
        }
        CreativeLayerKind::ChromaticDispersion {
            amount,
            radial_falloff,
            angle_deg,
            cyan_red_balance,
        } => {
            3u8.hash(h);
            hash_f32_slice(
                &[*amount, *radial_falloff, *angle_deg, *cyan_red_balance],
                h,
            );
        }
        CreativeLayerKind::TonalHeadroom {
            shadow_lift,
            shadow_range_lo,
            shadow_range_hi,
            highlight_pull,
            highlight_range_lo,
            highlight_range_hi,
        } => {
            10u8.hash(h);
            hash_f32_slice(
                &[
                    *shadow_lift,
                    *shadow_range_lo,
                    *shadow_range_hi,
                    *highlight_pull,
                    *highlight_range_lo,
                    *highlight_range_hi,
                ],
                h,
            );
        }
        CreativeLayerKind::BaseSubstrate {
            grain_texture_id,
            grain_opacity,
            halftone_texture_id,
            halftone_opacity,
            paper_texture_id,
            paper_opacity,
            scale,
            orthogonal_weave,
        } => {
            11u8.hash(h);
            grain_texture_id.hash(h);
            halftone_texture_id.hash(h);
            paper_texture_id.hash(h);
            hash_f32_slice(
                &[*grain_opacity, *halftone_opacity, *paper_opacity, *scale],
                h,
            );
            orthogonal_weave.hash(h);
        }
        CreativeLayerKind::TextureStack {
            texture_id,
            secondary_texture_id,
            mode,
            pass_count,
            scale,
            contrast,
            randomize_passes,
            tint,
            tint_strength,
        } => {
            12u8.hash(h);
            texture_id.hash(h);
            secondary_texture_id.hash(h);
            match mode {
                TextureStackMode::ScreenDiff => 0u8.hash(h),
                TextureStackMode::PaperBurn => 1u8.hash(h),
                TextureStackMode::SoftWeave => 2u8.hash(h),
                TextureStackMode::Single => 3u8.hash(h),
                TextureStackMode::Custom { passes } => {
                    4u8.hash(h);
                    passes.len().hash(h);
                    for p in passes {
                        p.texture_id.hash(h);
                        p.blend_mode.hash(h);
                        hash_f32_slice(
                            &[
                                p.opacity,
                                p.fill_opacity,
                                p.scale,
                                p.rotation_deg,
                                p.contrast,
                                p.exposure_bias,
                            ],
                            h,
                        );
                        p.flip_x.hash(h);
                        p.flip_y.hash(h);
                        p.invert.hash(h);
                    }
                }
            }
            pass_count.hash(h);
            hash_f32_slice(&[*scale, *contrast, *tint_strength], h);
            hash_f32_slice(tint, h);
            randomize_passes.hash(h);
        }
        CreativeLayerKind::AnalogGrain {
            amount,
            size,
            roughness,
            color_chroma,
            shadow_weight,
            highlight_rolloff,
        } => {
            13u8.hash(h);
            hash_f32_slice(
                &[
                    *amount,
                    *size,
                    *roughness,
                    *color_chroma,
                    *shadow_weight,
                    *highlight_rolloff,
                ],
                h,
            );
        }
        CreativeLayerKind::DustAndScratches {
            dust_density,
            hair_density,
            scratch_density,
            brightness,
            size,
            contrast,
        } => {
            14u8.hash(h);
            hash_f32_slice(
                &[
                    *dust_density,
                    *hair_density,
                    *scratch_density,
                    *brightness,
                    *size,
                    *contrast,
                ],
                h,
            );
        }
        CreativeLayerKind::LightLeak {
            style,
            amount,
            position,
            angle_deg,
            spread,
            color_a,
            color_b,
        } => {
            15u8.hash(h);
            style.hash(h);
            hash_f32_slice(&[*amount, position[0], position[1], *angle_deg, *spread], h);
            hash_f32_slice(color_a, h);
            hash_f32_slice(color_b, h);
        }
        CreativeLayerKind::FilmLut {
            profile_id,
            strength,
            shadow_toe_crush,
            matte_white_cap,
            dither,
        } => {
            16u8.hash(h);
            profile_id.hash(h);
            hash_f32_slice(
                &[*strength, *shadow_toe_crush, *matte_white_cap, *dither],
                h,
            );
        }
        CreativeLayerKind::GradientMap {
            stops,
            preserve_luma,
        } => {
            17u8.hash(h);
            stops.len().hash(h);
            for st in stops {
                hash_f32(st.pos, h);
                hash_f32_slice(&st.color, h);
            }
            hash_f32(*preserve_luma, h);
        }
        CreativeLayerKind::Halftone {
            pattern,
            frequency,
            angle_deg,
            contrast,
            dot_gain,
            ink_color,
            paper_color,
            color_mix,
        } => {
            18u8.hash(h);
            pattern.hash(h);
            hash_f32_slice(
                &[*frequency, *angle_deg, *contrast, *dot_gain, *color_mix],
                h,
            );
            hash_f32_slice(ink_color, h);
            hash_f32_slice(paper_color, h);
        }
        CreativeLayerKind::BorderFrame {
            style,
            width,
            aspect_inner,
            roughness,
            corner_radius,
            color,
            inner_shadow,
        } => {
            19u8.hash(h);
            style.hash(h);
            hash_f32_slice(
                &[
                    *width,
                    *aspect_inner,
                    *roughness,
                    *corner_radius,
                    *inner_shadow,
                ],
                h,
            );
            hash_f32_slice(color, h);
        }
    }
}

/// Zero-allocation deterministic hash of `recipe.look_seed` and `recipe.creative_layers`
/// (shared by Pass 2/3 caches and `DarkroomCompositor`'s `rune-light` emission key).
pub fn hash_creative_state<H: Hasher>(recipe: &DevelopRecipe, h: &mut H) {
    recipe.look_seed.hash(h);
    let slice = &recipe.creative_layers[..recipe.creative_layers.len().min(MAX_CREATIVE_LAYERS)];
    slice.len().hash(h);
    for layer in slice {
        hash_creative_layer(layer, h);
    }
}

// ── GPU Storage & Uniform Structs (Strict 16-Byte Alignment) ────────────────

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SpatialPassUniform {
    pub header: [u32; 4],
    pub dims: [u32; 4],
    pub crop_rect: [f32; 4],
    pub blend_if: [f32; 4],
    pub mask_ops: [u32; 4],
    pub luma_masks: [[f32; 4]; MAX_MASKS_PER_LAYER],
    pub p0: [f32; 4],
    pub p1: [f32; 4],
    pub p2: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CreativeLayerGpu {
    pub header: [u32; 4],
    pub extra: [u32; 4],
    pub weights: [f32; 4],
    pub blend_if: [f32; 4],
    pub mask_ops: [u32; 4],
    pub luma_masks: [[f32; 4]; MAX_MASKS_PER_LAYER],
    pub p0: [f32; 4],
    pub p1: [f32; 4],
    pub p2: [f32; 4],
    pub p3: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CreativeTexPassGpu {
    pub xf_a: [f32; 4],
    pub xf_b: [u32; 4],
    pub meta: [u32; 4],
    pub params: [f32; 4],
    pub tone: [f32; 4],
    pub tiling: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CreativeStackBuffer {
    pub header: [u32; 4],
    pub layers: [CreativeLayerGpu; MAX_CREATIVE_LAYERS],
    pub tex_passes: [CreativeTexPassGpu; MAX_CREATIVE_LAYERS * MAX_TEXTURE_PASSES],
    pub grad_stops: [[f32; 4]; MAX_CREATIVE_LAYERS * MAX_GRADIENT_MAP_STOPS],
}

const _: () = {
    assert!(std::mem::size_of::<SpatialPassUniform>() == 192);
    assert!(std::mem::size_of::<CreativeLayerGpu>() == 208);
    assert!(std::mem::size_of::<CreativeTexPassGpu>() == 96);
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveHdrSource {
    DevelopedHdr,
    OpticsA,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct CreativeMaskMeta {
    has_any_mask: bool,
    has_spatial: bool,
    /// Compact array slice index inside `creative_mask_atlas` (valid when `has_spatial`).
    mask_slice: u32,
    mask_ops: [u32; MAX_MASKS_PER_LAYER],
    luma_masks: [[f32; 4]; MAX_MASKS_PER_LAYER],
}

impl CreativeMaskMeta {
    fn hash_into<H: Hasher>(&self, h: &mut H) {
        self.has_any_mask.hash(h);
        self.has_spatial.hash(h);
        self.mask_slice.hash(h);
        self.mask_ops.hash(h);
        for lm in &self.luma_masks {
            hash_f32_slice(lm, h);
        }
    }
}

/// Cached Pass 2 spatial bind groups keyed by `(hdr_alloc_gen, has_optics_a, has_pyramid)` so
/// 120Hz optics slider drags create zero transient `wgpu::BindGroup`s per frame.
struct SpatialBindGroupCache {
    key: (u64, bool, bool),
    extract_dev: Option<wgpu::BindGroup>,
    extract_opt_a: Option<wgpu::BindGroup>,
    /// Pyramid level `i` as the source of the pass writing level `i + 1` or `i - 1`.
    levels: Option<[wgpu::BindGroup; SPATIAL_PYRAMID_LEVELS]>,
    apply_dev: wgpu::BindGroup,
    apply_opt_a: Option<wgpu::BindGroup>,
}

struct HdrTarget {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

impl HdrTarget {
    fn new(device: &wgpu::Device, label: &str, width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            _tex: tex,
            view,
            width: w,
            height: h,
        }
    }
}

struct SpatialPyramidGpu {
    spec: SpatialPyramidSpec,
    levels: [HdrTarget; SPATIAL_PYRAMID_LEVELS],
}

impl SpatialPyramidGpu {
    fn new(device: &wgpu::Device, spec: SpatialPyramidSpec) -> Self {
        Self {
            spec,
            levels: spec
                .dims
                .map(|[w, h]| HdrTarget::new(device, "creative pyramid level", w, h)),
        }
    }
}

/// Lazily initialized multi-pass creative GPU state owned by [`crate::DevelopGpuResources`].
pub(crate) struct CreativeGpuState {
    // Pass 1 (Cached Base Develop HDR)
    hdr_pipeline: wgpu::RenderPipeline,
    hdr_uniform_buffer: wgpu::Buffer,
    hdr_bind_group: Option<wgpu::BindGroup>,
    hdr_bind_group_key: Option<(u64, u64)>, // (photo_gen, adj_mask_atlas_gen)
    developed_hdr: Option<HdrTarget>,
    #[cfg(test)]
    pub(crate) pass_runs: [u32; 2],
    developed_hdr_clobbered: bool,
    hdr_alloc_gen: u64,
    hdr_cache_key: Option<u64>,

    // Pass 2 (Spatial Pyramid + Pre-Tonemap Optics; 2-target ping-pong DevelopedHdr <-> OpticsA)
    spatial_bgl_a: wgpu::BindGroupLayout,
    spatial_bgl_b: wgpu::BindGroupLayout,
    extract_pipeline: wgpu::RenderPipeline,
    downsample_pipeline: wgpu::RenderPipeline,
    upsample_pipeline: wgpu::RenderPipeline,
    apply_optics_pipeline: wgpu::RenderPipeline,
    spatial_uniform_buffer: wgpu::Buffer,
    spatial_stride: u32,
    optics_a: Option<HdrTarget>,
    pyramid: Option<SpatialPyramidGpu>,
    spatial_bg_cache: Option<SpatialBindGroupCache>,
    optics_cache_key: Option<u64>,
    active_hdr_source: ActiveHdrSource,

    // Pass 3 (Creative Stack Compositor)
    compose_shader: wgpu::ShaderModule,
    compose_bgl: wgpu::BindGroupLayout,
    compose_pipeline_layout: wgpu::PipelineLayout,
    compose_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    compose_bind_group: Option<wgpu::BindGroup>,
    compose_bg_key: Option<(u64, u64, u64, ActiveHdrSource)>,
    creative_stack_buffer: wgpu::Buffer,
    post_cache_key: Option<u64>,

    // Shared Creative Textures & Atlases
    repeat_sampler: wgpu::Sampler,
    creative_tex_dummy_view: wgpu::TextureView,
    /// Mipmapped tiles used by the current stack; `None` until a texture layer needs one.
    creative_tiles: Option<TileArray>,
    _creative_mask_dummy_tex: wgpu::Texture,
    creative_mask_dummy_view: wgpu::TextureView,
    creative_mask_atlas: Option<(wgpu::Texture, wgpu::TextureView, u32)>,
    uploaded_creative_masks_hash: Option<u64>,
    creative_mask_meta: [CreativeMaskMeta; MAX_CREATIVE_LAYERS],
    creative_lut_tex: wgpu::Texture,
    creative_lut_view: wgpu::TextureView,
    uploaded_lut_slots: [Option<(String, Option<Arc<ProfileLut3D>>)>; MAX_CREATIVE_LUT_SLOTS],
}

impl CreativeGpuState {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        develop_shader: &wgpu::ShaderModule,
        develop_pipeline_layout: &wgpu::PipelineLayout,
    ) -> Self {
        // Pass 1 pipeline (`vs_fullscreen` + `fs_develop_hdr` in `develop.wgsl`)
        let hdr_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("darkrune develop hdr pipeline"),
            layout: Some(develop_pipeline_layout),
            vertex: wgpu::VertexState {
                module: develop_shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: develop_shader,
                entry_point: Some("fs_develop_hdr"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let hdr_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("darkrune develop hdr uniforms"),
            size: std::mem::size_of::<DevelopUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Pass 2 (`shaders/creative_spatial.wgsl`)
        let spatial_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("darkrune creative_spatial.wgsl"),
            source: wgpu::ShaderSource::Wgsl(CREATIVE_SPATIAL_WGSL.into()),
        });
        let align = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let u_size = std::mem::size_of::<SpatialPassUniform>() as u32;
        let spatial_stride = u_size.div_ceil(align) * align;

        let spatial_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("darkrune creative spatial uniforms"),
            size: u64::from(spatial_stride) * (MAX_SPATIAL_STEPS as u64),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let tex2d_entry = |binding: u32, filterable: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let spatial_bgl_a = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("creative spatial bgl a"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(u64::from(u_size)),
                    },
                    count: None,
                },
                tex2d_entry(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let spatial_bgl_b = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("creative spatial bgl b"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(u64::from(u_size)),
                    },
                    count: None,
                },
                tex2d_entry(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex2d_entry(3, true),
                tex2d_entry(4, true),
                tex2d_entry(5, true),
                tex2d_entry(6, true),
                tex2d_entry(7, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let spatial_layout_a = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("creative spatial layout a"),
            bind_group_layouts: &[Some(&spatial_bgl_a)],
            immediate_size: 0,
        });
        let spatial_layout_b = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("creative spatial layout b"),
            bind_group_layouts: &[Some(&spatial_bgl_b)],
            immediate_size: 0,
        });

        let make_spatial_pipe = |label: &str,
                                 layout: &wgpu::PipelineLayout,
                                 fs_entry: &str,
                                 blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &spatial_shader,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &spatial_shader,
                    entry_point: Some(fs_entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let extract_pipeline = make_spatial_pipe(
            "creative extract bright",
            &spatial_layout_a,
            "fs_extract_bright",
            None,
        );
        let downsample_pipeline = make_spatial_pipe(
            "creative downsample",
            &spatial_layout_a,
            "fs_downsample",
            None,
        );
        // Accumulates glow in place: `level = level * weight (blend constant) + coarser levels`.
        let accumulate = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::Constant,
            operation: wgpu::BlendOperation::Add,
        };
        let upsample_pipeline = make_spatial_pipe(
            "creative upsample",
            &spatial_layout_a,
            "fs_upsample",
            Some(wgpu::BlendState {
                color: accumulate,
                alpha: accumulate,
            }),
        );
        let apply_optics_pipeline = make_spatial_pipe(
            "creative apply optics",
            &spatial_layout_b,
            "fs_apply_optics",
            None,
        );

        // Pass 3 (`shaders/creative_compose.wgsl`)
        let compose_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("darkrune creative_compose.wgsl"),
            source: wgpu::ShaderSource::Wgsl(CREATIVE_COMPOSE_WGSL.into()),
        });

        let compose_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("creative compose bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex2d_entry(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex2d_entry(4, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                tex2d_entry(8, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let compose_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("creative compose layout"),
                bind_group_layouts: &[Some(&compose_bgl)],
                immediate_size: 0,
            });

        let creative_stack_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("darkrune creative stack storage"),
            size: std::mem::size_of::<CreativeStackBuffer>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("darkrune creative repeat sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        // Bound while no texture layer is active, so tiles cost no VRAM until they are used.
        let creative_tex_dummy_view = create_tile_texture(device, 1, 1, 1).1;

        // 1x1x1 dummy Rgba16Float D2Array used when no creative layer has spatial masks (0 B idle VRAM).
        // The real compact 512x512xN Rgba16Float array (N = active spatial layers only, 2 MiB/slice vs
        // 24 MiB eager 12-slice allocation) is allocated lazily to eliminate 8-bit feather banding.
        let creative_mask_dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("darkrune creative mask dummy 1x1x1 rgba16f"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CREATIVE_MASK_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let creative_mask_dummy_view =
            creative_mask_dummy_tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });

        // Stacked 33x33x(33*4) Rgba16Float 3D LUT texture for up to 4 simultaneous FilmLut layers
        let lut_sz = PROFILE_LUT_SIZE as u32;
        let creative_lut_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("darkrune creative film lut 33x33x132 rgba16f"),
            size: wgpu::Extent3d {
                width: lut_sz,
                height: lut_sz,
                depth_or_array_layers: lut_sz * (MAX_CREATIVE_LUT_SLOTS as u32),
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let creative_lut_view = creative_lut_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let identity_lut = ProfileLut3D::identity(PROFILE_LUT_SIZE);
        for slot in 0..MAX_CREATIVE_LUT_SLOTS {
            write_creative_lut_slot(queue, &creative_lut_tex, slot as u32, &identity_lut);
        }

        Self {
            hdr_pipeline,
            hdr_uniform_buffer,
            hdr_bind_group: None,
            hdr_bind_group_key: None,
            developed_hdr: None,
            #[cfg(test)]
            pass_runs: [0, 0],
            developed_hdr_clobbered: false,
            hdr_alloc_gen: 0,
            hdr_cache_key: None,
            spatial_bgl_a,
            spatial_bgl_b,
            extract_pipeline,
            downsample_pipeline,
            upsample_pipeline,
            apply_optics_pipeline,
            spatial_uniform_buffer,
            spatial_stride,
            optics_a: None,
            pyramid: None,
            spatial_bg_cache: None,
            optics_cache_key: None,
            active_hdr_source: ActiveHdrSource::DevelopedHdr,
            compose_shader,
            compose_bgl,
            compose_pipeline_layout,
            compose_pipelines: HashMap::new(),
            compose_bind_group: None,
            compose_bg_key: None,
            creative_stack_buffer,
            post_cache_key: None,
            repeat_sampler,
            creative_tex_dummy_view,
            creative_tiles: None,
            _creative_mask_dummy_tex: creative_mask_dummy_tex,
            creative_mask_dummy_view,
            creative_mask_atlas: None,
            uploaded_creative_masks_hash: None,
            creative_mask_meta: [CreativeMaskMeta::default(); MAX_CREATIVE_LAYERS],
            creative_lut_tex,
            creative_lut_view,
            uploaded_lut_slots: std::array::from_fn(|_| None),
        }
    }

    /// Releases offscreen HDR render targets, the spatial pyramid, and the creative
    /// mask atlas when the creative stack is empty/disabled so idle VRAM is returned immediately.
    /// Returns `true` if any offscreen textures were dropped.
    pub(crate) fn release_idle_vram(&mut self) -> bool {
        let had_resources = self.developed_hdr.is_some()
            || self.optics_a.is_some()
            || self.pyramid.is_some()
            || self.creative_mask_atlas.is_some()
            || self.creative_tiles.is_some();
        if !had_resources {
            return false;
        }
        self.developed_hdr = None;
        self.developed_hdr_clobbered = false;
        self.optics_a = None;
        self.pyramid = None;
        self.spatial_bg_cache = None;
        self.creative_mask_atlas = None;
        self.creative_tiles = None;
        self.uploaded_creative_masks_hash = None;
        self.creative_mask_meta = [CreativeMaskMeta::default(); MAX_CREATIVE_LAYERS];
        self.hdr_cache_key = None;
        self.optics_cache_key = None;
        self.post_cache_key = None;
        self.compose_bind_group = None;
        self.compose_bg_key = None;
        self.active_hdr_source = ActiveHdrSource::DevelopedHdr;
        self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
        true
    }

    #[cfg(test)]
    pub(crate) fn has_allocated_offscreen_vram(&self) -> bool {
        self.developed_hdr.is_some()
            || self.optics_a.is_some()
            || self.pyramid.is_some()
            || self.creative_mask_atlas.is_some()
            || self.creative_tiles.is_some()
    }

    /// Texture IDs currently resident on the GPU.
    #[cfg(test)]
    pub(crate) fn resident_tiles(&self) -> Vec<&str> {
        self.creative_tiles
            .iter()
            .flat_map(|t| &t.slots)
            .flatten()
            .map(|(id, _)| id.as_str())
            .collect()
    }

    fn active_mask_atlas_view(&self) -> &wgpu::TextureView {
        self.creative_mask_atlas
            .as_ref()
            .map_or(&self.creative_mask_dummy_view, |(_, v, _)| v)
    }

    /// Uploads the tiles `layers` sample that are not resident yet, reusing slots of tiles no
    /// longer in use and growing the array only when it is full.
    fn ensure_tiles_uploaded(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[CreativeLayer],
    ) {
        let mut needed: Vec<String> = layers.iter().flat_map(layer_texture_ids).collect();
        needed.sort_unstable();
        needed.dedup();
        if needed.is_empty() {
            return;
        }
        if self
            .creative_tiles
            .as_ref()
            .is_none_or(|t| t.slots.len() < needed.len())
        {
            let capacity = needed.len().next_power_of_two();
            let levels = BUILTIN_TEXTURE_SIZE.ilog2() + 1;
            let (texture, view) =
                create_tile_texture(device, BUILTIN_TEXTURE_SIZE, capacity as u32, levels);
            self.creative_tiles = Some(TileArray {
                texture,
                view,
                slots: vec![None; capacity],
            });
            self.compose_bind_group = None;
            self.compose_bg_key = None;
        }
        let Some(tiles) = self.creative_tiles.as_mut() else {
            return;
        };
        for id in &needed {
            if tiles.slot(id).is_some() {
                continue;
            }
            let free = tiles.slots.iter().position(|s| {
                s.as_ref()
                    .is_none_or(|(resident, _)| needed.binary_search(resident).is_err())
            });
            if let (Some(slot), Some(tex)) = (free, TextureBank::global().resolve_mipped(id)) {
                upload_mipped_tile(queue, &tiles.texture, slot as u32, &tex);
                tiles.slots[slot] = Some((id.clone(), tex));
            }
        }
    }

    /// Packs a texture pass, or an empty one when its texture is missing.
    fn pack_tex_pass(&self, spec: &TexturePassSpec, pattern: TexturePattern) -> CreativeTexPassGpu {
        let resident = self
            .creative_tiles
            .as_ref()
            .and_then(|t| t.slot(&spec.texture_id));
        let (slot, tone) = resident.map_or((NO_TEX_SLOT, [0.0; 4]), |(slot, tex)| {
            let correlation = tex.patch_correlation(pattern.tiling);
            (slot, [tex.mean, tex.gain, correlation, pattern.lod_base])
        });
        let xf = pattern.xf;
        CreativeTexPassGpu {
            xf_a: [xf.offset[0], xf.offset[1], xf.scale, xf.angle_rad],
            xf_b: [
                u32::from(xf.rot_90),
                u32::from(xf.flip_x),
                u32::from(xf.flip_y),
                u32::from(spec.flip_x),
            ],
            meta: [
                u32::from(spec.flip_y),
                slot,
                spec.blend_mode.to_uniform_u32(),
                u32::from(spec.invert),
            ],
            params: [
                spec.opacity,
                spec.fill_opacity,
                spec.contrast,
                spec.exposure_bias,
            ],
            tone,
            tiling: [pattern.tiling.to_uniform_u32(), pattern.seed, 0, 0],
        }
    }

    fn ensure_creative_masks_uploaded(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sanitized_layers: &[CreativeLayer],
    ) {
        let masks_hash = {
            let mut h = DefaultHasher::new();
            sanitized_layers.len().hash(&mut h);
            for l in sanitized_layers {
                hash_mask_items(&l.masks, &mut h);
            }
            h.finish()
        };
        if self.uploaded_creative_masks_hash == Some(masks_hash) {
            return;
        }

        let (baked_layers, meta) = bake_creative_mask_atlas(sanitized_layers);
        self.creative_mask_meta = meta;
        let needed_slices = baked_layers.len() as u32;
        if needed_slices > 0 {
            let need_realloc = self
                .creative_mask_atlas
                .as_ref()
                .is_none_or(|(_, _, slices)| *slices != needed_slices);
            if need_realloc {
                let had_prev = self.creative_mask_atlas.take().is_some();
                if had_prev {
                    let _ = device.poll(wgpu::PollType::Poll);
                }
                let tile_sz = LAYER_MASK_TILE_SIZE as u32;
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("darkrune creative mask array rgba16f"),
                    size: wgpu::Extent3d {
                        width: tile_sz,
                        height: tile_sz,
                        depth_or_array_layers: needed_slices,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: CREATIVE_MASK_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    ..Default::default()
                });
                self.creative_mask_atlas = Some((tex, view, needed_slices));
                self.spatial_bg_cache = None;
                self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
            }
            let (tex, _, _) = self.creative_mask_atlas.as_ref().unwrap();
            let tile_sz = LAYER_MASK_TILE_SIZE as u32;
            for (slice_idx, tile_rgba16f) in baked_layers {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: slice_idx,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(&tile_rgba16f),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(tile_sz * 8),
                        rows_per_image: Some(tile_sz),
                    },
                    wgpu::Extent3d {
                        width: tile_sz,
                        height: tile_sz,
                        depth_or_array_layers: 1,
                    },
                );
            }
        } else if self.creative_mask_atlas.take().is_some() {
            self.spatial_bg_cache = None;
            self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
            let _ = device.poll(wgpu::PollType::Poll);
        }
        self.uploaded_creative_masks_hash = Some(masks_hash);
    }

    fn ensure_film_lut_slot(
        &mut self,
        queue: &wgpu::Queue,
        slot: usize,
        profile_id: &str,
        profiles_dir: Option<&Path>,
    ) -> bool {
        let slot = slot.min(MAX_CREATIVE_LUT_SLOTS - 1);
        let canonical = canonical_profile_id(profile_id);
        let lut = resolve_profile_lut(&canonical, profiles_dir);
        let active = lut.is_some();
        let unchanged =
            self.uploaded_lut_slots[slot]
                .as_ref()
                .is_some_and(|(cached_id, cached_lut)| {
                    cached_id == &canonical
                        && match (cached_lut, &lut) {
                            (None, None) => true,
                            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                            _ => false,
                        }
                });
        if !unchanged {
            if let Some(lut_ref) = lut.as_deref() {
                write_creative_lut_slot(queue, &self.creative_lut_tex, slot as u32, lut_ref);
            } else {
                let identity = ProfileLut3D::identity(PROFILE_LUT_SIZE);
                write_creative_lut_slot(queue, &self.creative_lut_tex, slot as u32, &identity);
            }
            self.uploaded_lut_slots[slot] = Some((canonical, lut));
        }
        active
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_passes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        photo_generation: u64,
        image_size: [u32; 2],
        recipe: &DevelopRecipe,
        base_uniforms: &DevelopUniforms,
        profiles_dir: Option<&Path>,
        develop_bgl: &wgpu::BindGroupLayout,
        photo_view: &wgpu::TextureView,
        linear_sampler: &wgpu::Sampler,
        curve_lut_view: &wgpu::TextureView,
        adj_mask_atlas_view: &wgpu::TextureView,
        adj_mask_atlas_gen: u64,
        profile_lut_view: &wgpu::TextureView,
        viewport_uniform_buffer: &wgpu::Buffer,
    ) {
        // ════════════════════════════════════════════════════════════════════
        // Phase A: CPU prep, target sizing, and ALL queue.write_buffer /
        // queue.write_texture uploads BEFORE opening any render pass on
        // `encoder` (keeps MetalQueue `Shared::recording == 0` so buffers
        // never permanently pin to per-frame staging blits!).
        // ════════════════════════════════════════════════════════════════════
        let sanitized: Vec<CreativeLayer> = recipe
            .creative_layers
            .iter()
            .take(MAX_CREATIVE_LAYERS)
            .map(CreativeLayer::sanitized)
            .collect();

        // Ensure creative layer mask atlas is up to date before Pass 2 & Pass 3
        self.ensure_creative_masks_uploaded(device, queue, &sanitized);

        // Compute viewport-adaptive HDR frame dimensions with pinch-zoom hysteresis:
        // <=2560px at fit, up to min(photo_long, max_dim.min(6144)) on moderate zoom,
        // and crisp 1:1 up to min(photo_long, max_dim) when effective pixel scale >= 0.95.
        let max_dim = device.limits().max_texture_dimension_2d;
        let current_hdr = self.developed_hdr.as_ref().map(|t| (t.width, t.height));
        let (hdr_w, hdr_h) =
            resolve_hdr_size_with_hysteresis(image_size, base_uniforms, max_dim, current_hdr);

        // Reallocate offscreen HDR texture only when dimensions change (release old targets first!)
        let need_hdr_alloc = self
            .developed_hdr
            .as_ref()
            .is_none_or(|t| t.width != hdr_w || t.height != hdr_h);
        if need_hdr_alloc {
            let had_prev =
                self.developed_hdr.is_some() || self.optics_a.is_some() || self.pyramid.is_some();
            self.developed_hdr = None;
            self.developed_hdr_clobbered = false;
            self.optics_a = None;
            self.pyramid = None;
            self.spatial_bg_cache = None;
            self.compose_bind_group = None;
            self.compose_bg_key = None;
            if had_prev {
                let _ = device.poll(wgpu::PollType::Poll);
            }
            self.developed_hdr = Some(HdrTarget::new(
                device,
                "creative developed_hdr",
                hdr_w,
                hdr_h,
            ));
            self.hdr_cache_key = None;
            self.optics_cache_key = None;
            self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
        }

        // Rebuild Pass 1 bind group when photo generation or adjustment mask atlas changes
        let want_hdr_bg_key = (photo_generation, adj_mask_atlas_gen);
        if self.hdr_bind_group.is_none() || self.hdr_bind_group_key != Some(want_hdr_bg_key) {
            self.hdr_bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("darkrune develop hdr bg"),
                layout: develop_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.hdr_uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(photo_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(linear_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(curve_lut_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(adj_mask_atlas_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(profile_lut_view),
                    },
                ],
            }));
            self.hdr_bind_group_key = Some(want_hdr_bg_key);
            self.hdr_cache_key = None;
            self.optics_cache_key = None;
        }

        // Identify active Pass 2 pre-tonemap optics layers
        let pre_indices: Vec<usize> = sanitized
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                if !l.enabled || l.opacity <= 1e-5 || l.stage() != CreativeStage::PreTonemapLinear {
                    return None;
                }
                let active_amt = match &l.kind {
                    CreativeLayerKind::Halation { amount, .. }
                    | CreativeLayerKind::Bloom { amount, .. }
                    | CreativeLayerKind::LensBlur { amount, .. }
                    | CreativeLayerKind::ChromaticDispersion { amount, .. } => *amount > 1e-5,
                    _ => false,
                };
                active_amt.then_some(i)
            })
            .collect();

        let hdr_key = compute_hdr_cache_key(photo_generation, hdr_w, hdr_h, recipe, base_uniforms);

        let mut need_pass1 = false;
        let mut need_pass2 = false;
        let mut next_optics_key: Option<u64> = None;
        let mut next_active_src = self.active_hdr_source;
        let mut next_clobbered = self.developed_hdr_clobbered;
        let mut encoded_ops: Vec<SpatialOp> = Vec::new();

        if pre_indices.is_empty() {
            if self.optics_a.is_some() || self.pyramid.is_some() {
                self.optics_a = None;
                self.pyramid = None;
                self.spatial_bg_cache = None;
                self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
                let _ = device.poll(wgpu::PollType::Poll);
            }
            need_pass1 = self.hdr_cache_key != Some(hdr_key) || self.developed_hdr_clobbered;
            self.active_hdr_source = ActiveHdrSource::DevelopedHdr;
            self.optics_cache_key = None;
        } else {
            let crop_rect = if base_uniforms.overlay_flags[2] > 0.5 {
                let cx = base_uniforms.geo_crop[0].clamp(0.0, 0.99);
                let cy = base_uniforms.geo_crop[1].clamp(0.0, 0.99);
                let cw = base_uniforms.geo_crop[2].clamp(0.01, (1.0 - cx).max(0.01));
                let ch = base_uniforms.geo_crop[3].clamp(0.01, (1.0 - cy).max(0.01));
                [cx, cy, cw, ch]
            } else {
                [0.0, 0.0, 1.0, 1.0]
            };

            let optics_key = {
                let mut h = DefaultHasher::new();
                hdr_key.hash(&mut h);
                hash_f32_slice(&crop_rect, &mut h);
                pre_indices.len().hash(&mut h);
                for &idx in &pre_indices {
                    idx.hash(&mut h);
                    hash_creative_layer(&sanitized[idx], &mut h);
                    self.creative_mask_meta[idx].hash_into(&mut h);
                }
                h.finish()
            };

            if self.optics_cache_key != Some(optics_key) {
                need_pass1 = self.hdr_cache_key != Some(hdr_key) || self.developed_hdr_clobbered;
                need_pass2 = true;
                next_optics_key = Some(optics_key);

                let need_pyramid = pre_indices.iter().any(|&idx| {
                    matches!(
                        sanitized[idx].kind,
                        CreativeLayerKind::Halation { .. }
                            | CreativeLayerKind::Bloom { .. }
                            | CreativeLayerKind::LensBlur { .. }
                    )
                });
                if self.optics_a.is_none() {
                    self.optics_a = Some(HdrTarget::new(device, "creative optics_a", hdr_w, hdr_h));
                    self.spatial_bg_cache = None;
                    self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
                }
                if need_pyramid {
                    let spec = SpatialPyramidSpec::new(
                        hdr_w,
                        hdr_h,
                        photo_long_in_hdr_px(image_size, base_uniforms, hdr_w),
                    );
                    if self.pyramid.as_ref().is_none_or(|p| p.spec != spec) {
                        self.pyramid = Some(SpatialPyramidGpu::new(device, spec));
                        self.spatial_bg_cache = None;
                        self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
                    }
                } else if self.pyramid.take().is_some() {
                    self.spatial_bg_cache = None;
                    self.hdr_alloc_gen = self.hdr_alloc_gen.wrapping_add(1);
                    let _ = device.poll(wgpu::PollType::Poll);
                }

                // Collect all SpatialPassUniforms into one dynamic-offset upload buffer,
                // ping-ponging exclusively between `DevelopedHdr` and `OpticsA` (2 targets max).
                let mut uniform_steps: Vec<SpatialPassUniform> = Vec::new();
                let mut cur_src = ActiveHdrSource::DevelopedHdr;
                let mut clobbers_dev_hdr = false;

                let pyr_spec = self.pyramid.as_ref().map(|p| p.spec);

                for &layer_idx in &pre_indices {
                    let layer = &sanitized[layer_idx];
                    let dst = match cur_src {
                        ActiveHdrSource::DevelopedHdr => ActiveHdrSource::OpticsA,
                        ActiveHdrSource::OpticsA => ActiveHdrSource::DevelopedHdr,
                    };
                    if dst == ActiveHdrSource::DevelopedHdr {
                        clobbers_dev_hdr = true;
                    }
                    let mask_meta = self.creative_mask_meta[layer_idx];
                    let mut base_mask_flags =
                        pack_spatial_mask_flags(layer.mask_inverted, &mask_meta);
                    if layer.blend_if_underlying.is_some() {
                        base_mask_flags |= 1 << 7;
                    }
                    let bif = layer.blend_if_underlying.unwrap_or_default();
                    let blend_if_vec = [bif.black_lo, bif.black_hi, bif.white_lo, bif.white_hi];

                    let blank = SpatialPassUniform {
                        crop_rect,
                        ..SpatialPassUniform::zeroed()
                    };
                    let apply_base = SpatialPassUniform {
                        header: [0, base_mask_flags, mask_meta.mask_slice, 0],
                        dims: [hdr_w, hdr_h, 0, 0],
                        blend_if: blend_if_vec,
                        mask_ops: mask_meta.mask_ops,
                        luma_masks: mask_meta.luma_masks,
                        ..blank
                    };
                    let level_dims = |level: usize| {
                        let [w, h] = pyr_spec.map_or([1, 1], |s| s.dims[level]);
                        [w, h, 0, 0]
                    };
                    // Level 0 + downsample chain; `extract` holds the bright-pass uniforms.
                    let mut build_pyramid = |extract: SpatialPassUniform, levels: usize| {
                        encoded_ops.push(SpatialOp::Extract {
                            src: cur_src,
                            step: uniform_steps.len() as u32,
                        });
                        uniform_steps.push(SpatialPassUniform {
                            dims: level_dims(0),
                            ..extract
                        });
                        for level in 1..levels {
                            encoded_ops.push(SpatialOp::Downsample {
                                dst_level: level,
                                step: uniform_steps.len() as u32,
                            });
                            uniform_steps.push(SpatialPassUniform {
                                dims: level_dims(level),
                                ..blank
                            });
                        }
                    };

                    // `glow = (radius, uniforms shared by the bright pass and the apply pass)`
                    let glow = match &layer.kind {
                        CreativeLayerKind::Halation {
                            amount,
                            threshold,
                            radius,
                            scatter,
                            red_shift,
                            tint,
                        } => {
                            let gain = *amount * layer.opacity * (0.65 + 0.7 * scatter);
                            let [r, g, b] = halation_extract_tint(*red_shift);
                            Some((
                                *radius,
                                [threshold.max(0.1), HALATION_KNEE, 0.0, 0.0],
                                [r, g, b, 0.0],
                                [tint[0] * gain, tint[1] * gain, tint[2] * gain, 0.0],
                            ))
                        }
                        CreativeLayerKind::Bloom {
                            amount,
                            threshold,
                            radius,
                            warmth,
                            contrast_preserve,
                        } => {
                            let gain = *amount * layer.opacity * 0.6;
                            let (warm, cool) = (warmth.max(0.0), (-warmth).max(0.0));
                            Some((
                                *radius,
                                [threshold.max(0.05), BLOOM_KNEE, *contrast_preserve, 0.0],
                                [1.0, 1.0, 1.0, 0.0],
                                [
                                    gain * (1.0 + warm * 0.22 - cool * 0.12),
                                    gain * (1.0 + warmth * 0.04),
                                    gain * (1.0 - warm * 0.16 + cool * 0.22),
                                    0.0,
                                ],
                            ))
                        }
                        _ => None,
                    };
                    let apply = if let Some((radius, p0, p1, p2)) = glow {
                        let extract = SpatialPassUniform { p0, p1, ..blank };
                        build_pyramid(extract, SPATIAL_PYRAMID_LEVELS);
                        let weights = spatial_glow_level_weights(radius);
                        for level in (0..SPATIAL_PYRAMID_LEVELS - 1).rev() {
                            // The coarsest level enters scaled; finer ones arrive accumulated.
                            let coarsest = level + 2 == SPATIAL_PYRAMID_LEVELS;
                            let scale = if coarsest { weights[level + 1] } else { 1.0 };
                            encoded_ops.push(SpatialOp::Upsample {
                                dst_level: level,
                                weight: weights[level],
                                step: uniform_steps.len() as u32,
                            });
                            uniform_steps.push(SpatialPassUniform {
                                dims: level_dims(level),
                                p0: [scale, 0.0, 0.0, 0.0],
                                ..blank
                            });
                        }
                        SpatialPassUniform {
                            header: [3, base_mask_flags, mask_meta.mask_slice, 0],
                            p0,
                            p1,
                            p2,
                            ..apply_base
                        }
                    } else {
                        match &layer.kind {
                            CreativeLayerKind::LensBlur {
                                amount,
                                focus_center,
                                focus_radius,
                                feather,
                                tilt_deg,
                                linear_band,
                            } => {
                                let copy = SpatialPassUniform {
                                    header: [1, 0, 0, 0],
                                    ..blank
                                };
                                build_pyramid(copy, LENS_BLUR_LEVELS);
                                let (sin, cos) = tilt_deg.to_radians().sin_cos();
                                let flags = base_mask_flags | u32::from(*linear_band);
                                let max_sigma = *amount * layer.opacity * LENS_BLUR_MAX_SIGMA;
                                let texel_ref = pyr_spec.map_or(1.0, |s| s.texel_ref);
                                SpatialPassUniform {
                                    header: [5, flags, mask_meta.mask_slice, 0],
                                    p0: [
                                        max_sigma,
                                        focus_center[0],
                                        focus_center[1],
                                        *focus_radius,
                                    ],
                                    p1: [feather.max(0.02), sin, cos, texel_ref],
                                    ..apply_base
                                }
                            }
                            CreativeLayerKind::ChromaticDispersion {
                                amount,
                                radial_falloff,
                                angle_deg,
                                cyan_red_balance,
                            } => {
                                let dir = dispersion_fixed_dir(
                                    *angle_deg,
                                    hdr_w as f32 * crop_rect[2],
                                    hdr_h as f32 * crop_rect[3],
                                );
                                let flags = base_mask_flags | u32::from(dir.is_some());
                                let [dir_x, dir_y] = dir.unwrap_or_default();
                                SpatialPassUniform {
                                    header: [6, flags, mask_meta.mask_slice, 0],
                                    p0: [
                                        *amount * 0.012 * layer.opacity,
                                        *radial_falloff,
                                        1.0 + cyan_red_balance * 0.4,
                                        1.0 - cyan_red_balance * 0.4,
                                    ],
                                    p1: [dir_x, dir_y, 0.0, 0.0],
                                    ..apply_base
                                }
                            }
                            _ => continue,
                        }
                    };
                    encoded_ops.push(SpatialOp::Apply {
                        src: cur_src,
                        dst,
                        step: uniform_steps.len() as u32,
                    });
                    uniform_steps.push(apply);

                    cur_src = dst;
                }

                // Upload Pass 2 spatial uniforms while encoder is still clean (recording == 0)
                if !uniform_steps.is_empty() {
                    let stride = self.spatial_stride as usize;
                    let mut packed = vec![0u8; uniform_steps.len() * stride];
                    for (i, u_step) in uniform_steps.iter().enumerate() {
                        let bytes = bytemuck::bytes_of(u_step);
                        packed[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                    }
                    queue.write_buffer(&self.spatial_uniform_buffer, 0, &packed);
                }

                next_active_src = cur_src;
                next_clobbered = clobbers_dev_hdr;
            }
        }

        // Upload Pass 1 uniforms BEFORE opening any render pass on `encoder`
        if need_pass1 {
            queue.write_buffer(
                &self.hdr_uniform_buffer,
                0,
                bytemuck::bytes_of(base_uniforms),
            );
        }

        // Pack & upload Pass 3 CreativeStackBuffer BEFORE opening any render pass on `encoder`
        let post_key = {
            let mut h = DefaultHasher::new();
            hdr_w.hash(&mut h);
            hdr_h.hash(&mut h);
            recipe.look_seed.hash(&mut h);
            if let Some(dir) = profiles_dir {
                dir.hash(&mut h);
            }
            sanitized.len().hash(&mut h);
            for (orig_idx, layer) in sanitized.iter().enumerate() {
                if layer.stage() == CreativeStage::PostTonemapDisplay {
                    orig_idx.hash(&mut h);
                    hash_creative_layer(layer, &mut h);
                    self.creative_mask_meta[orig_idx].hash_into(&mut h);
                }
            }
            h.finish()
        };

        if self.post_cache_key != Some(post_key) {
            self.ensure_tiles_uploaded(device, queue, &sanitized);
            let stack_buf = self.build_creative_stack_buffer(
                queue,
                hdr_w,
                hdr_h,
                recipe.look_seed,
                &sanitized,
                profiles_dir,
            );
            queue.write_buffer(
                &self.creative_stack_buffer,
                0,
                bytemuck::bytes_of(&stack_buf),
            );
            self.post_cache_key = Some(post_key);
        }

        // ════════════════════════════════════════════════════════════════════
        // Phase B: Encode Pass 1 & Pass 2 render passes on `encoder` using
        // cached bind groups (zero per-frame bind-group churn).
        // ════════════════════════════════════════════════════════════════════
        #[cfg(test)]
        {
            self.pass_runs[0] += u32::from(need_pass1);
            self.pass_runs[1] += u32::from(need_pass2);
        }
        if need_pass1 {
            let dev_hdr = self.developed_hdr.as_ref().unwrap();
            let hdr_bg = self.hdr_bind_group.as_ref().unwrap();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("creative pass 1 develop_hdr"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dev_hdr.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.hdr_pipeline);
            pass.set_bind_group(0, hdr_bg, &[]);
            pass.draw(0..3, 0..1);
            self.hdr_cache_key = Some(hdr_key);
            self.developed_hdr_clobbered = false;
        }

        if need_pass2 {
            self.ensure_spatial_bind_groups(device, linear_sampler);
            let cache = self.spatial_bg_cache.as_ref().unwrap();
            let dev_view = &self.developed_hdr.as_ref().unwrap().view;
            let opt_a_view = &self.optics_a.as_ref().unwrap().view;

            for op in encoded_ops {
                match op {
                    SpatialOp::Extract { src, step } => {
                        let pyr = self.pyramid.as_ref().unwrap();
                        let bg = match src {
                            ActiveHdrSource::DevelopedHdr => cache.extract_dev.as_ref().unwrap(),
                            ActiveHdrSource::OpticsA => cache.extract_opt_a.as_ref().unwrap(),
                        };
                        let mut pass =
                            begin_hdr_pass(encoder, "creative extract bright", &pyr.levels[0].view);
                        pass.set_pipeline(&self.extract_pipeline);
                        pass.set_bind_group(0, bg, &[step * self.spatial_stride]);
                        pass.draw(0..3, 0..1);
                    }
                    SpatialOp::Downsample { dst_level, step } => {
                        let pyr = self.pyramid.as_ref().unwrap();
                        let bg = &cache.levels.as_ref().unwrap()[dst_level - 1];
                        let mut pass = begin_hdr_pass(
                            encoder,
                            "creative downsample",
                            &pyr.levels[dst_level].view,
                        );
                        pass.set_pipeline(&self.downsample_pipeline);
                        pass.set_bind_group(0, bg, &[step * self.spatial_stride]);
                        pass.draw(0..3, 0..1);
                    }
                    SpatialOp::Upsample {
                        dst_level,
                        weight,
                        step,
                    } => {
                        let pyr = self.pyramid.as_ref().unwrap();
                        let bg = &cache.levels.as_ref().unwrap()[dst_level + 1];
                        let mut pass = begin_hdr_pass_with_load(
                            encoder,
                            "creative upsample",
                            &pyr.levels[dst_level].view,
                            wgpu::LoadOp::Load,
                        );
                        let k = f64::from(weight);
                        pass.set_pipeline(&self.upsample_pipeline);
                        pass.set_blend_constant(wgpu::Color {
                            r: k,
                            g: k,
                            b: k,
                            a: 0.0,
                        });
                        pass.set_bind_group(0, bg, &[step * self.spatial_stride]);
                        pass.draw(0..3, 0..1);
                    }
                    SpatialOp::Apply { src, dst, step } => {
                        let bg = match src {
                            ActiveHdrSource::DevelopedHdr => &cache.apply_dev,
                            ActiveHdrSource::OpticsA => cache.apply_opt_a.as_ref().unwrap(),
                        };
                        let dst_view = match dst {
                            ActiveHdrSource::DevelopedHdr => dev_view,
                            ActiveHdrSource::OpticsA => opt_a_view,
                        };
                        let mut pass = begin_hdr_pass(encoder, "creative apply optics", dst_view);
                        pass.set_pipeline(&self.apply_optics_pipeline);
                        pass.set_bind_group(0, bg, &[step * self.spatial_stride]);
                        pass.draw(0..3, 0..1);
                    }
                }
            }

            self.developed_hdr_clobbered = next_clobbered;
            self.active_hdr_source = next_active_src;
            self.optics_cache_key = next_optics_key;
        }

        // ── Ensure Pass 3 Compose BindGroup Matches Current HDR View ────────
        let want_bg_key = (
            photo_generation,
            adj_mask_atlas_gen,
            self.hdr_alloc_gen,
            self.active_hdr_source,
        );
        if self.compose_bg_key != Some(want_bg_key) || self.compose_bind_group.is_none() {
            let hdr_view = match self.active_hdr_source {
                ActiveHdrSource::DevelopedHdr => &self.developed_hdr.as_ref().unwrap().view,
                ActiveHdrSource::OpticsA => &self.optics_a.as_ref().unwrap().view,
            };
            self.compose_bind_group = Some(
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("darkrune creative compose bg"),
                    layout: &self.compose_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: viewport_uniform_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(photo_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(linear_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.repeat_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(hdr_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(
                                self.creative_tiles
                                    .as_ref()
                                    .map_or(&self.creative_tex_dummy_view, |t| &t.view),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(
                                self.active_mask_atlas_view(),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::TextureView(&self.creative_lut_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: wgpu::BindingResource::TextureView(adj_mask_atlas_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 9,
                            resource: self.creative_stack_buffer.as_entire_binding(),
                        },
                    ],
                }),
            );
            self.compose_bg_key = Some(want_bg_key);
        }
    }

    fn ensure_spatial_bind_groups(
        &mut self,
        device: &wgpu::Device,
        linear_sampler: &wgpu::Sampler,
    ) {
        let want_key = (
            self.hdr_alloc_gen,
            self.optics_a.is_some(),
            self.pyramid.is_some(),
        );
        if self
            .spatial_bg_cache
            .as_ref()
            .is_some_and(|c| c.key == want_key)
        {
            return;
        }

        let u_size = std::mem::size_of::<SpatialPassUniform>() as u64;
        let uniform_res = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.spatial_uniform_buffer,
            offset: 0,
            size: wgpu::BufferSize::new(u_size),
        });
        let make_bgl_a = |label: &str, view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.spatial_bgl_a,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_res.clone(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(linear_sampler),
                    },
                ],
            })
        };

        let dev_view = &self.developed_hdr.as_ref().unwrap().view;
        let opt_a_view = self.optics_a.as_ref().map(|t| &t.view);
        let mask_atlas_view = self.active_mask_atlas_view();

        let (extract_dev, extract_opt_a, levels) = if let Some(ref pyr) = self.pyramid {
            let ex_dev = Some(make_bgl_a("creative extract dev bg", dev_view));
            let ex_opt = opt_a_view.map(|v| make_bgl_a("creative extract opt_a bg", v));
            let ds = std::array::from_fn(|i| make_bgl_a("creative level bg", &pyr.levels[i].view));
            (ex_dev, ex_opt, Some(ds))
        } else {
            (None, None, None)
        };

        let make_bgl_b = |label: &str, src_view: &wgpu::TextureView| {
            // When no spatial pyramid is allocated (ChromaticDispersion only), bind `src_view` as
            // the dummy read-only pyramid bindings so we never create a read/write hazard with `dst`.
            let (p0, p1, p2, p3, p4) = if let Some(ref pyr) = self.pyramid {
                (
                    &pyr.levels[0].view,
                    &pyr.levels[1].view,
                    &pyr.levels[2].view,
                    &pyr.levels[3].view,
                    &pyr.levels[4].view,
                )
            } else {
                (src_view, src_view, src_view, src_view, src_view)
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.spatial_bgl_b,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_res.clone(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(linear_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(p0),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(p1),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(p2),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(p3),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(p4),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(mask_atlas_view),
                    },
                ],
            })
        };

        let apply_dev = make_bgl_b("creative apply dev bg", dev_view);
        let apply_opt_a = opt_a_view.map(|v| make_bgl_b("creative apply opt_a bg", v));

        self.spatial_bg_cache = Some(SpatialBindGroupCache {
            key: want_key,
            extract_dev,
            extract_opt_a,
            levels,
            apply_dev,
            apply_opt_a,
        });
    }

    pub(crate) fn draw_compose(
        &mut self,
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        let Some(bg) = self.compose_bind_group.as_ref() else {
            return;
        };
        let pipeline = self
            .compose_pipelines
            .entry(target_format)
            .or_insert_with(|| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("darkrune creative compose pipeline"),
                    layout: Some(&self.compose_pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &self.compose_shader,
                        entry_point: Some("vs_main"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &self.compose_shader,
                        entry_point: Some("fs_main"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: target_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        ..Default::default()
                    },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            });

        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bg, &[]);
        pass.draw(0..6, 0..1);
    }

    fn build_creative_stack_buffer(
        &mut self,
        queue: &wgpu::Queue,
        hdr_w: u32,
        hdr_h: u32,
        look_seed: u64,
        sanitized: &[CreativeLayer],
        profiles_dir: Option<&Path>,
    ) -> CreativeStackBuffer {
        let mut buf = CreativeStackBuffer::zeroed();
        let mut out_idx = 0usize;
        let mut next_lut_slot = 0usize;

        for (orig_idx, layer) in sanitized.iter().enumerate() {
            if !layer.enabled
                || layer.opacity <= 1e-5
                || layer.fill_opacity <= 1e-5
                || layer.stage() != CreativeStage::PostTonemapDisplay
                || out_idx >= MAX_CREATIVE_LAYERS
            {
                continue;
            }

            let mask_meta = self.creative_mask_meta[orig_idx];
            let mut flags = 0u32;
            if layer.mask_inverted {
                flags |= 1 << 0;
            }
            if mask_meta.has_any_mask {
                flags |= 1 << 1;
            }
            if mask_meta.has_spatial {
                flags |= 1 << 2;
            }
            if layer.blend_if_underlying.is_some() {
                flags |= 1 << 5;
            }

            let bif = layer.blend_if_underlying.unwrap_or_default();
            let layer_seed_u32 = derive_seed_u32(look_seed, layer.seed, 0);
            let mut gpu_layer = CreativeLayerGpu {
                header: [0, layer.blend_mode.to_uniform_u32(), layer_seed_u32, flags],
                extra: [mask_meta.mask_slice, 0, 0, 0],
                weights: [layer.opacity, layer.fill_opacity, 0.0, 0.0],
                blend_if: [bif.black_lo, bif.black_hi, bif.white_lo, bif.white_hi],
                mask_ops: mask_meta.mask_ops,
                luma_masks: mask_meta.luma_masks,
                p0: [0.0; 4],
                p1: [0.0; 4],
                p2: [0.0; 4],
                p3: [0.0; 4],
            };

            match &layer.kind {
                CreativeLayerKind::TonalHeadroom {
                    shadow_lift,
                    shadow_range_lo,
                    shadow_range_hi,
                    highlight_pull,
                    highlight_range_lo,
                    highlight_range_hi,
                } => {
                    gpu_layer.header[0] = 10;
                    gpu_layer.p0 = [
                        *shadow_lift,
                        *shadow_range_lo,
                        *shadow_range_hi,
                        *highlight_pull,
                    ];
                    gpu_layer.p1 = [*highlight_range_lo, *highlight_range_hi, 0.0, 0.0];
                }
                CreativeLayerKind::BaseSubstrate {
                    grain_texture_id,
                    grain_opacity,
                    halftone_texture_id,
                    halftone_opacity,
                    paper_texture_id,
                    paper_opacity,
                    scale,
                    orthogonal_weave,
                } => {
                    gpu_layer.header[0] = 11;
                    if *orthogonal_weave {
                        gpu_layer.header[3] |= 1 << 6;
                    }
                    gpu_layer.p0 = [*grain_opacity, *halftone_opacity, *paper_opacity, 0.0];
                    let pass_base = out_idx * MAX_TEXTURE_PASSES;
                    let ids = [
                        grain_texture_id,
                        halftone_texture_id,
                        paper_texture_id,
                        paper_texture_id,
                    ];
                    for (i, id) in ids.into_iter().enumerate() {
                        let pattern = derive_texture_pattern(
                            look_seed,
                            layer.seed,
                            i as u32,
                            id,
                            *scale * SUBSTRATE_PASS_SCALES[i],
                            0.0,
                            true,
                            (i >= 2).then(|| i as u8 - 2),
                        );
                        let spec = TexturePassSpec {
                            texture_id: id.clone(),
                            ..TexturePassSpec::default()
                        };
                        buf.tex_passes[pass_base + i] = self.pack_tex_pass(&spec, pattern);
                    }
                }
                CreativeLayerKind::TextureStack {
                    texture_id,
                    secondary_texture_id,
                    mode,
                    pass_count,
                    scale,
                    contrast,
                    randomize_passes,
                    tint,
                    tint_strength,
                } => {
                    gpu_layer.header[0] = 12;
                    let tint_mul = texture_tint_multiplier(*tint, *tint_strength);
                    gpu_layer.p0 = [tint_mul[0], tint_mul[1], tint_mul[2], 0.0];
                    let passes = resolve_texture_stack_passes(
                        texture_id,
                        secondary_texture_id.as_deref(),
                        mode,
                        *pass_count,
                        *scale,
                        *contrast,
                        layer.fill_opacity,
                        layer.blend_mode,
                    );
                    let pass_base = out_idx * MAX_TEXTURE_PASSES;
                    let mut valid_passes = 0usize;
                    for (pi, spec) in passes.into_iter().take(MAX_TEXTURE_PASSES).enumerate() {
                        let pattern = derive_texture_pattern(
                            look_seed,
                            layer.seed,
                            pi as u32,
                            &spec.texture_id,
                            spec.scale,
                            spec.rotation_deg,
                            *randomize_passes,
                            Some(0),
                        );
                        let packed = self.pack_tex_pass(&spec, pattern);
                        if packed.meta[1] == NO_TEX_SLOT {
                            continue;
                        }
                        buf.tex_passes[pass_base + valid_passes] = packed;
                        valid_passes += 1;
                    }
                    if valid_passes == 0 {
                        continue;
                    }
                    gpu_layer.extra[2] = valid_passes as u32;
                }
                CreativeLayerKind::AnalogGrain {
                    amount,
                    size,
                    roughness,
                    color_chroma,
                    shadow_weight,
                    highlight_rolloff,
                } => {
                    gpu_layer.header[0] = 13;
                    gpu_layer.p0 = [*amount, *size, *roughness, *color_chroma];
                    gpu_layer.p1 = [*shadow_weight, *highlight_rolloff, 0.0, 0.0];
                }
                CreativeLayerKind::DustAndScratches {
                    dust_density,
                    hair_density,
                    scratch_density,
                    brightness,
                    size,
                    contrast,
                } => {
                    gpu_layer.header[0] = 14;
                    gpu_layer.p0 = [*dust_density, *hair_density, *scratch_density, *brightness];
                    gpu_layer.p1 = [*size, *contrast, 0.0, 0.0];
                }
                CreativeLayerKind::LightLeak {
                    style,
                    amount,
                    position,
                    angle_deg,
                    spread,
                    color_a,
                    color_b,
                } => {
                    gpu_layer.header[0] = 15;
                    gpu_layer.extra[2] = style.to_uniform_u32();
                    gpu_layer.p0 = [*amount, position[0], position[1], angle_deg.to_radians()];
                    gpu_layer.p1 = [*spread, color_a[0], color_a[1], color_a[2]];
                    gpu_layer.p2 = [color_b[0], color_b[1], color_b[2], 0.0];
                }
                CreativeLayerKind::FilmLut {
                    profile_id,
                    strength,
                    shadow_toe_crush,
                    matte_white_cap,
                    dither,
                } => {
                    gpu_layer.header[0] = 16;
                    let slot = next_lut_slot.min(MAX_CREATIVE_LUT_SLOTS - 1);
                    if next_lut_slot < MAX_CREATIVE_LUT_SLOTS {
                        next_lut_slot += 1;
                    }
                    let has_lut = self.ensure_film_lut_slot(queue, slot, profile_id, profiles_dir);
                    if has_lut {
                        gpu_layer.header[3] |= 1 << 7;
                    }
                    gpu_layer.extra[2] = slot as u32;
                    gpu_layer.p0 = [*strength, *shadow_toe_crush, *matte_white_cap, *dither];
                }
                CreativeLayerKind::GradientMap {
                    stops,
                    preserve_luma,
                } => {
                    gpu_layer.header[0] = 17;
                    let count = stops.len().min(MAX_GRADIENT_MAP_STOPS);
                    gpu_layer.extra[2] = count as u32;
                    gpu_layer.p0 = [*preserve_luma, 0.0, 0.0, 0.0];
                    let base = out_idx * MAX_GRADIENT_MAP_STOPS;
                    for (si, st) in stops.iter().take(count).enumerate() {
                        buf.grad_stops[base + si] = [st.pos, st.color[0], st.color[1], st.color[2]];
                    }
                }
                CreativeLayerKind::Halftone {
                    pattern,
                    frequency,
                    angle_deg,
                    contrast,
                    dot_gain,
                    ink_color,
                    paper_color,
                    color_mix,
                } => {
                    gpu_layer.header[0] = 18;
                    gpu_layer.extra[2] = pattern.to_uniform_u32();
                    gpu_layer.p0 = [*frequency, angle_deg.to_radians(), *contrast, *dot_gain];
                    gpu_layer.p1 = [ink_color[0], ink_color[1], ink_color[2], *color_mix];
                    gpu_layer.p2 = [paper_color[0], paper_color[1], paper_color[2], 0.0];
                }
                CreativeLayerKind::BorderFrame {
                    style,
                    width,
                    aspect_inner,
                    roughness,
                    corner_radius,
                    color,
                    inner_shadow,
                } => {
                    gpu_layer.header[0] = 19;
                    gpu_layer.extra[2] = style.to_uniform_u32();
                    gpu_layer.p0 = [*width, *aspect_inner, *roughness, *corner_radius];
                    gpu_layer.p1 = [color[0], color[1], color[2], *inner_shadow];
                }
                _ => continue,
            }

            buf.layers[out_idx] = gpu_layer;
            out_idx += 1;
        }

        buf.header = [out_idx as u32, hdr_w, hdr_h, MAX_CREATIVE_LUT_SLOTS as u32];
        buf
    }
}

enum SpatialOp {
    Extract {
        src: ActiveHdrSource,
        step: u32,
    },
    Downsample {
        dst_level: usize,
        step: u32,
    },
    Upsample {
        dst_level: usize,
        weight: f32,
        step: u32,
    },
    Apply {
        src: ActiveHdrSource,
        dst: ActiveHdrSource,
        step: u32,
    },
}

/// Mipmapped `R8Unorm` tiles as a texture array, one slot per tile in use.
struct TileArray {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    slots: Vec<Option<(String, Arc<MippedTexture>)>>,
}

impl TileArray {
    fn slot(&self, id: &str) -> Option<(u32, &MippedTexture)> {
        let id = id.trim();
        self.slots.iter().enumerate().find_map(|(i, s)| match s {
            Some((resident, tex)) if resident == id => Some((i as u32, tex.as_ref())),
            _ => None,
        })
    }
}

fn create_tile_texture(
    device: &wgpu::Device,
    size: u32,
    layers: u32,
    mip_level_count: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("darkrune creative texture tiles r8unorm"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}

/// Texture IDs a layer samples, trimmed as [`TextureBank`] does.
fn layer_texture_ids(layer: &CreativeLayer) -> Vec<String> {
    if !layer.enabled || layer.opacity <= 1e-5 || layer.fill_opacity <= 1e-5 {
        return Vec::new();
    }
    match &layer.kind {
        CreativeLayerKind::BaseSubstrate {
            grain_texture_id,
            grain_opacity,
            halftone_texture_id,
            halftone_opacity,
            paper_texture_id,
            paper_opacity,
            ..
        } => [
            (grain_texture_id, *grain_opacity),
            (halftone_texture_id, *halftone_opacity),
            (paper_texture_id, *paper_opacity),
        ]
        .into_iter()
        .filter(|(_, opacity)| *opacity > 1e-4)
        .map(|(id, _)| id.trim().to_owned())
        .collect(),
        CreativeLayerKind::TextureStack {
            texture_id,
            secondary_texture_id,
            mode,
            pass_count,
            ..
        } => resolve_texture_stack_passes(
            texture_id,
            secondary_texture_id.as_deref(),
            mode,
            *pass_count,
            1.0,
            0.0,
            1.0,
            layer.blend_mode,
        )
        .into_iter()
        .map(|p| p.texture_id.trim().to_owned())
        .collect(),
        _ => Vec::new(),
    }
}

fn pack_spatial_mask_flags(mask_inverted: bool, meta: &CreativeMaskMeta) -> u32 {
    let mut f = 0u32;
    if mask_inverted {
        f |= 1 << 1;
    }
    if meta.has_any_mask {
        f |= 1 << 2;
    }
    if meta.has_spatial {
        f |= 1 << 3;
    }
    f
}

fn begin_hdr_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'e wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
    begin_hdr_pass_with_load(encoder, label, view, clear)
}

fn begin_hdr_pass_with_load<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'e wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        occlusion_query_set: None,
        timestamp_writes: None,
        multiview_mask: None,
    })
}

/// Long edge of the whole uncropped photo measured in HDR target pixels: the size reference of
/// the optics pyramid, so a crop (or the crop tool) never resizes a glow relative to the subject.
fn photo_long_in_hdr_px(image_size: [u32; 2], uniforms: &DevelopUniforms, hdr_w: u32) -> f32 {
    let swap = (uniforms.geo_xform[1].round() as u32) % 2 == 1;
    let long = image_size[0].max(image_size[1]).max(1) as f32;
    let ori_w = image_size[usize::from(swap)].max(1) as f32;
    let crop_w = if uniforms.overlay_flags[2] > 0.5 {
        1.0
    } else {
        let cx = uniforms.geo_crop[0].clamp(0.0, 0.99);
        uniforms.geo_crop[2].clamp(0.01, (1.0 - cx).max(0.01))
    };
    long * hdr_w as f32 / (ori_w * crop_w).max(1.0)
}

struct HdrSizingContext {
    fw: f32,
    fh: f32,
    photo_w: u32,
    photo_h: u32,
    photo_long: f32,
    zoomed_or_loupe: bool,
    max_cap: u32,
    desired: (u32, u32),
}

fn scale_frame_to_long_edge(fw: f32, fh: f32, photo_long: f32, target_long: f32) -> (u32, u32) {
    if photo_long > target_long {
        let s = target_long / photo_long;
        (
            (fw * s).round().max(1.0) as u32,
            (fh * s).round().max(1.0) as u32,
        )
    } else {
        (fw.round().max(1.0) as u32, fh.round().max(1.0) as u32)
    }
}

fn compute_hdr_sizing_context(
    image_size: [u32; 2],
    uniforms: &DevelopUniforms,
    max_dim: u32,
) -> HdrSizingContext {
    let img_w = image_size[0].max(1) as f32;
    let img_h = image_size[1].max(1) as f32;
    let rot_q = (uniforms.geo_xform[1].round() as u32) % 4;
    let (ori_w, ori_h) = if rot_q % 2 == 1 {
        (img_h, img_w)
    } else {
        (img_w, img_h)
    };
    let crop_mode = uniforms.overlay_flags[2] > 0.5;
    let (fw, fh) = if crop_mode {
        (ori_w, ori_h)
    } else {
        let cx = uniforms.geo_crop[0].clamp(0.0, 0.99);
        let cy = uniforms.geo_crop[1].clamp(0.0, 0.99);
        let cw = uniforms.geo_crop[2].clamp(0.01, (1.0 - cx).max(0.01));
        let ch = uniforms.geo_crop[3].clamp(0.01, (1.0 - cy).max(0.01));
        ((ori_w * cw).round().max(1.0), (ori_h * ch).round().max(1.0))
    };

    let photo_w = fw.round().max(1.0) as u32;
    let photo_h = fh.round().max(1.0) as u32;
    let photo_long = fw.max(fh);
    let zoom = uniforms.camera[0].max(0.05);
    let loupe_enabled = uniforms.viewport_extra[1] > 0.5;
    let zoomed_or_loupe = zoom > 1.05 || loupe_enabled;
    let max_dim = max_dim.max(1);

    let (vp_w, vp_h) = if uniforms.slot_rect[2] > 1.0 && uniforms.slot_rect[3] > 1.0 {
        (uniforms.slot_rect[2], uniforms.slot_rect[3])
    } else if uniforms.dims[0] > 1.0 && uniforms.dims[1] > 1.0 {
        (uniforms.dims[0], uniforms.dims[1])
    } else {
        let fallback_cap = if zoomed_or_loupe {
            max_dim.min(ZOOM_HDR_MAX_EDGE)
        } else {
            max_dim.min(FIT_HDR_MAX_EDGE)
        };
        (fallback_cap as f32, fallback_cap as f32)
    };

    let fit_scale = (vp_w / fw).min(vp_h / fh);
    let eff_zoom = if loupe_enabled {
        zoom.max(uniforms.loupe_params[2].max(1.25))
    } else if zoomed_or_loupe {
        zoom
    } else {
        1.0
    };
    let effective_pixel_scale = fit_scale * eff_zoom;

    // Fit view stays strictly capped at 2560px (~33 MiB, zero 8K bloat at fit).
    // Moderate zoom allows up to min(photo_long, max_dim.min(6144)).
    // Crisp 1:1 / 200% zoom or loupe (effective_pixel_scale >= 0.95) allows up to min(photo_long, max_dim).
    let max_cap = if !zoomed_or_loupe {
        max_dim.min(FIT_HDR_MAX_EDGE)
    } else if effective_pixel_scale >= 0.95 {
        max_dim
    } else {
        max_dim.min(ZOOM_HDR_MAX_EDGE)
    };

    let desired_long = (photo_long * effective_pixel_scale * 1.25).ceil().max(1.0);
    let target_long = if desired_long >= photo_long {
        photo_long.min(max_cap as f32)
    } else {
        let raw = (desired_long as u32).min(max_cap);
        let bucketed = raw.div_ceil(HDR_SIZE_BUCKET) * HDR_SIZE_BUCKET;
        (bucketed.min(max_cap) as f32).min(photo_long)
    };
    let desired = scale_frame_to_long_edge(fw, fh, photo_long, target_long);

    HdrSizingContext {
        fw,
        fh,
        photo_w,
        photo_h,
        photo_long,
        zoomed_or_loupe,
        max_cap,
        desired,
    }
}

#[cfg(test)]
pub(crate) fn compute_hdr_size(
    image_size: [u32; 2],
    uniforms: &DevelopUniforms,
    max_dim: u32,
) -> (u32, u32) {
    compute_hdr_sizing_context(image_size, uniforms, max_dim).desired
}

/// Resolves the offscreen HDR target size with hysteresis so continuous pinch-zoom reuses an
/// existing slightly larger target (within 25%) and grows with 25% headroom rather than
/// reallocating and re-running Pass 1+2 on every 128px step, while immediately shrinking back
/// down to `<= 2560px` fit when `zoom <= 1.05 && !loupe_enabled`.
pub(crate) fn resolve_hdr_size_with_hysteresis(
    image_size: [u32; 2],
    uniforms: &DevelopUniforms,
    max_dim: u32,
    current: Option<(u32, u32)>,
) -> (u32, u32) {
    let ctx = compute_hdr_sizing_context(image_size, uniforms, max_dim);
    let Some((cur_w, cur_h)) = current else {
        return ctx.desired;
    };
    let (want_w, want_h) = ctx.desired;
    if (cur_w, cur_h) == (want_w, want_h) {
        return (cur_w, cur_h);
    }

    // Reallocate immediately if aspect ratio changed (crop/rotation/photo switch) or current target
    // exceeds the active photo's native frame dimensions.
    let cur_aspect = cur_w as f32 / cur_h.max(1) as f32;
    let want_aspect = want_w as f32 / want_h.max(1) as f32;
    if (cur_aspect - want_aspect).abs() > 0.02 || cur_w > ctx.photo_w || cur_h > ctx.photo_h {
        return ctx.desired;
    }

    let cur_long = cur_w.max(cur_h);
    let want_long = want_w.max(want_h);

    if !ctx.zoomed_or_loupe {
        // Returned to fit view: shrink immediately if holding an oversized zoom target (>2560px).
        if cur_long > FIT_HDR_MAX_EDGE {
            return ctx.desired;
        }
        // Within fit range, keep an existing slightly larger target within 25% across minor window jitter.
        if want_w <= cur_w
            && want_h <= cur_h
            && (want_long as f32) >= (cur_long as f32 * ZOOM_HYSTERESIS_MIN_RATIO)
        {
            return (cur_w, cur_h);
        }
        return ctx.desired;
    }

    // Zoomed / loupe active: respect device cap, reuse existing target within 25% slack, or grow
    // with 25% headroom to amortize smooth pinch-zoom steps.
    if cur_long > ctx.max_cap {
        return ctx.desired;
    }
    if want_w <= cur_w && want_h <= cur_h {
        if (want_long as f32) >= (cur_long as f32 * ZOOM_HYSTERESIS_MIN_RATIO) {
            return (cur_w, cur_h);
        }
        return ctx.desired;
    }

    let grown_raw = ((want_long as f32 * ZOOM_GROW_HEADROOM).ceil() as u32).min(ctx.max_cap);
    let grown_bucket = grown_raw.div_ceil(HDR_SIZE_BUCKET) * HDR_SIZE_BUCKET;
    let grown_long = (grown_bucket.min(ctx.max_cap) as f32).min(ctx.photo_long);
    scale_frame_to_long_edge(ctx.fw, ctx.fh, ctx.photo_long, grown_long)
}

/// Computes a cache key covering ONLY Pass 1 inputs (`image_generation`, HDR size, base develop
/// uniforms excluding camera/overlays/soft-proof, tone curves, camera profile, and adjustment layers).
/// Deliberately excludes `recipe.creative_layers` and `recipe.look_seed` so creative tweaks skip Pass 1!
fn compute_hdr_cache_key(
    generation: u64,
    hdr_w: u32,
    hdr_h: u32,
    recipe: &DevelopRecipe,
    u: &DevelopUniforms,
) -> u64 {
    let mut h = DefaultHasher::new();
    generation.hash(&mut h);
    hdr_w.hash(&mut h);
    hdr_h.hash(&mut h);
    (u.overlay_flags[2] > 0.5).hash(&mut h); // crop_mode
    hash_f32(u.viewport_extra[0], &mut h); // view_color_range
    hash_f32_slice(&u.dims[2..4], &mut h);
    hash_f32_slice(&u.tone_a, &mut h);
    hash_f32_slice(&u.tone_b, &mut h);
    hash_f32_slice(&u.color_fx, &mut h);
    hash_f32_slice(&u.shadows_wheel, &mut h);
    hash_f32_slice(&u.midtones_wheel, &mut h);
    hash_f32_slice(&u.highlights_wheel, &mut h);
    hash_f32_slice(&u.master_wheel, &mut h);
    for b in &u.hsl {
        hash_f32_slice(b, &mut h);
    }
    hash_f32_slice(&u.detail, &mut h);
    hash_f32_slice(&u.atmosphere, &mut h);
    hash_f32_slice(&u.levels, &mut h);
    hash_f32_slice(&u.bw_channels[0], &mut h);
    hash_f32_slice(&u.bw_channels[1], &mut h);
    hash_f32_slice(&u.bw_split, &mut h);
    hash_f32_slice(&u.geo_crop, &mut h);
    hash_f32_slice(&u.geo_xform, &mut h);
    hash_f32_slice(&u.levels_r_in, &mut h);
    hash_f32_slice(&u.levels_g_in, &mut h);
    hash_f32_slice(&u.levels_b_in, &mut h);
    hash_f32_slice(&u.levels_rgb_out, &mut h);
    hash_f32_slice(&u.levels_b_out_curve[0..2], &mut h);
    hash_f32(u.levels_b_out_curve[3], &mut h); // exclude film_curve (applied in Pass 3!)
    hash_f32_slice(&u.detail_ext, &mut h);
    hash_f32_slice(&u.style_modes, &mut h);
    for v in &u.advanced_color {
        hash_f32_slice(v, &mut h);
    }
    for v in &u.skin_tone {
        hash_f32_slice(v, &mut h);
    }
    hash_f32_slice(&u.lens, &mut h);
    hash_f32_slice(&u.geo_keystone, &mut h);
    hash_f32_slice(&u.viewport_extra[2..4], &mut h);
    hash_f32_slice(&u.mask_overlay[2..4], &mut h);
    for v in &u.layer_meta {
        hash_f32_slice(v, &mut h);
    }
    for v in &u.layer_adj {
        hash_f32_slice(v, &mut h);
    }
    for v in &u.layer_luma_a {
        hash_f32_slice(v, &mut h);
    }
    for v in &u.layer_luma_b {
        hash_f32_slice(v, &mut h);
    }
    for v in &u.heal_spots {
        hash_f32_slice(v, &mut h);
    }
    hash_f32_slice(&u.film_neg_a, &mut h);
    hash_f32_slice(&u.film_neg_b, &mut h);
    hash_f32_slice(&u.profile_params, &mut h);
    hash_f32_slice(&u.detail_nr, &mut h);
    hash_f32_slice(&u.optics_ext, &mut h);
    hash_f32_slice(&u.recon_ext, &mut h);
    recipe.camera_profile.hash(&mut h);
    for pts in [
        &recipe.curves.rgb,
        &recipe.curves.luma,
        &recipe.curves.red,
        &recipe.curves.green,
        &recipe.curves.blue,
    ] {
        pts.len().hash(&mut h);
        for &[x, y] in pts {
            hash_f32(x, &mut h);
            hash_f32(y, &mut h);
        }
    }
    for l in &recipe.layers {
        hash_mask_items(&l.masks, &mut h);
    }
    h.finish()
}

fn upload_mipped_tile(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    array_layer: u32,
    tile: &MippedTexture,
) {
    for (mip_level, level) in tile.levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip_level as u32,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: array_layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &level.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(level.width),
                rows_per_image: Some(level.height),
            },
            wgpu::Extent3d {
                width: level.width,
                height: level.height,
                depth_or_array_layers: 1,
            },
        );
    }
}

fn write_creative_lut_slot(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    slot: u32,
    lut: &ProfileLut3D,
) {
    let size = PROFILE_LUT_SIZE as u32;
    let rgba16f = lut.to_rgba16f();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: slot * size,
            },
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&rgba16f),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 8),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: size,
        },
    );
}

type BakedMaskTile = (u32, Vec<[f16; 4]>);

/// Bakes each creative layer's spatial mask items into per-item `Rgba16Float` channels (`0..4`) of
/// a compact `512×512` array slice (`0..active_spatial_count`, 2 MiB/slice vs 24 MiB eager
/// 12-slice allocation), preserving f16 feather precision and ordered evaluation of mixed
/// `Add`/`Subtract`/`Intersect` chains matching `creative_math::PreparedLayerMasks::evaluate`.
fn bake_creative_mask_atlas(
    layers: &[CreativeLayer],
) -> (Vec<BakedMaskTile>, [CreativeMaskMeta; MAX_CREATIVE_LAYERS]) {
    type DecodedRaster = (u32, u32, Vec<u8>);
    let mut meta = [CreativeMaskMeta::default(); MAX_CREATIVE_LAYERS];
    let mut baked_tiles: Vec<BakedMaskTile> = Vec::new();
    let tile_sz = LAYER_MASK_TILE_SIZE;
    let denom = (tile_sz - 1) as f32;

    for (layer_idx, layer) in layers.iter().take(MAX_CREATIVE_LAYERS).enumerate() {
        let mut mask_ops = [0u32; MAX_MASKS_PER_LAYER];
        let mut luma_masks = [[0.0f32; 4]; MAX_MASKS_PER_LAYER];
        let mut spatial_slots: Vec<(usize, &LayerMaskItem, Option<DecodedRaster>)> = Vec::new();
        let mut has_any_enabled = false;

        for (slot_idx, item) in layer
            .masks
            .iter()
            .filter(|m| m.enabled)
            .take(MAX_MASKS_PER_LAYER)
            .enumerate()
        {
            has_any_enabled = true;
            let op_code = item.op.to_uniform_f32() as u32;
            if let MaskShape::LumaRange {
                low,
                high,
                low_falloff,
                high_falloff,
            } = item.shape
            {
                mask_ops[slot_idx] = 2u32 | (op_code << 2) | (u32::from(item.inverted) << 4);
                luma_masks[slot_idx] = [low, high, low_falloff, high_falloff];
            } else {
                mask_ops[slot_idx] = 1u32 | (op_code << 2);
                let decoded = item.shape.decode_raster_u8();
                spatial_slots.push((slot_idx, item, decoded));
            }
        }

        let has_spatial = !spatial_slots.is_empty();
        let mask_slice = if has_spatial {
            baked_tiles.len() as u32
        } else {
            0
        };
        meta[layer_idx] = CreativeMaskMeta {
            has_any_mask: has_any_enabled,
            has_spatial,
            mask_slice,
            mask_ops,
            luma_masks,
        };

        if !has_spatial {
            continue;
        }

        let mut tile = vec![[f16::ZERO; 4]; tile_sz * tile_sz];
        for ly in 0..tile_sz {
            let v = ly as f32 / denom;
            let row_off = ly * tile_sz;
            for lx in 0..tile_sz {
                let u = lx as f32 / denom;
                let mut channels = [f16::ZERO; 4];
                for &(slot_idx, item, ref raster_opt) in &spatial_slots {
                    let mut val = if let Some((rw, rh, bytes)) = raster_opt {
                        sample_raster_u8_local(bytes, *rw, *rh, u, v)
                    } else if matches!(item.shape, MaskShape::RasterMask { .. }) {
                        0.0
                    } else {
                        evaluate_spatial_mask_shape(&item.shape, u, v)
                    };
                    if item.inverted {
                        val = 1.0 - val;
                    }
                    channels[slot_idx] = f16::from_f32(val.clamp(0.0, 1.0));
                }
                tile[row_off + lx] = channels;
            }
        }
        baked_tiles.push((mask_slice, tile));
    }

    (baked_tiles, meta)
}

#[inline]
fn sample_raster_u8_local(bytes: &[u8], width: u32, height: u32, u: f32, v: f32) -> f32 {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || bytes.len() < w * h {
        return 0.0;
    }
    let fx = u.clamp(0.0, 1.0) * (w.saturating_sub(1)) as f32;
    let fy = v.clamp(0.0, 1.0) * (h.saturating_sub(1)) as f32;
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let get = |x: usize, y: usize| bytes[y * w + x] as f32 * (1.0 / 255.0);
    let a = get(x0, y0) + (get(x1, y0) - get(x0, y0)) * tx;
    let b = get(x0, y1) + (get(x1, y1) - get(x0, y1)) * tx;
    (a + (b - a) * ty).clamp(0.0, 1.0)
}

#[cfg(test)]
mod mask_fingerprint_tests {
    use std::hash::{DefaultHasher, Hasher};

    #[test]
    fn a_one_character_mask_edit_changes_the_fingerprint_wherever_it_is() {
        let fingerprint = |data: &str| {
            let mut h = DefaultHasher::new();
            super::hash_raster_b64(256, 256, data, &mut h);
            h.finish()
        };
        let mask = "A".repeat(87_381);
        let before = fingerprint(&mask);
        for at in (0..mask.len()).step_by(997).chain([mask.len() - 1]) {
            let mut edited = mask.clone();
            edited.replace_range(at..=at, "B");
            assert_ne!(fingerprint(&edited), before, "edit at {at} went unseen");
        }
    }
}
