//! Rune `Compositor<AppState>` hosting our single-pass linear `Rgba16Float` WGSL develop shader
//! and real-time image-emitting `rune-light` 2D Radiance Cascades GI + directional bevel lighting.

use darkrune_engine::{DevelopGpuResources, DevelopUniforms};
use rune::compose::{CacheTrim, Compositor, DeviceKey, Frame, is_glyph};
use rune::render::{Instance, Kind, NO_CLIP};
use rune_light::{LightRenderer, Prim, Scene as LightScene};

use crate::backdrop_cache::{BackdropInputs, BackdropScalars, BackdropTexture, Plan, settings_key};
use crate::frame_stats::FrameStats;
use crate::photo_light::PhotoLightRig;
use crate::state::{AppState, PHOTO_VIEWPORT_MARK};
use crate::ui::lighting::{
    LightRole, PrimStack, compute_photo_frame_rect, instance_to_prim, intersect_clip_rects,
    lighting_settings, mark_material, mark_role,
};

const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const UI_UNORM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const UI_SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Allocation bucket step (device px) for offscreen lighting targets & `LightRenderer`.
/// Rounding up to 128px buckets avoids per-frame pipeline + target rebuild storms during
/// interactive window resize drags while preserving continuous live ambient lighting.
const LIGHT_ALLOC_BUCKET: u32 = 128;

/// Shrink hysteresis margin (device px) so shrinking a window slightly never reallocates,
/// while large shrinks (e.g. 4K -> compact) still reclaim VRAM cleanly.
const LIGHT_SHRINK_HYSTERESIS: u32 = 256;

/// Layers turned less than this (radians, about 1.7 degrees) still light as if upright. Edit
/// Mode's jiggle stays below it, so cards keep their bevels and shadows while they move instead
/// of losing them and popping back when they settle.
const MAX_LIT_TURN: f32 = 0.03;

/// Minimal fullscreen shader that converts premultiplied sRGB glyph texels (`Rgba8Unorm`,
/// written when `srgb_blend == true`) into premultiplied linear (`Rgba16Float`) via
/// `srgb_to_linear(rgb / a) * a` so anti-aliased glyph edges never darken.
const TEXT_LINEARIZE_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn srgb_to_linear_ch(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let raw = textureLoad(src_tex, vec2<i32>(pos.xy), 0);
    if (raw.a <= 1e-5) {
        return vec4<f32>(0.0);
    }
    let straight = clamp(raw.rgb / raw.a, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin = vec3<f32>(
        srgb_to_linear_ch(straight.r),
        srgb_to_linear_ch(straight.g),
        srgb_to_linear_ch(straight.b),
    );
    return vec4<f32>(lin * raw.a, raw.a);
}
"#;

pub(crate) fn bucket_light_alloc_size(size: (u32, u32)) -> (u32, u32) {
    let round_up = |v: u32| v.max(1).div_ceil(LIGHT_ALLOC_BUCKET) * LIGHT_ALLOC_BUCKET;
    (round_up(size.0), round_up(size.1))
}

pub(crate) fn should_rebuild_light_resources(
    alloc_size: (u32, u32),
    frame_size: (u32, u32),
) -> bool {
    if frame_size.0 > alloc_size.0 || frame_size.1 > alloc_size.1 {
        return true;
    }
    let target = bucket_light_alloc_size(frame_size);
    alloc_size.0 > target.0.saturating_add(LIGHT_SHRINK_HYSTERESIS)
        || alloc_size.1 > target.1.saturating_add(LIGHT_SHRINK_HYSTERESIS)
}

struct TextLinearizePipeline {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl TextLinearizePipeline {
    fn new(device: &wgpu::Device) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("darkroom text_lin bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("darkroom text_lin shader"),
            source: wgpu::ShaderSource::Wgsl(TEXT_LINEARIZE_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("darkroom text_lin layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("darkroom text_lin pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { bgl, pipeline }
    }

    fn bind_source(&self, device: &wgpu::Device, src_view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("darkroom text_lin bg"),
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src_view),
            }],
        })
    }
}

struct HdrTex {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
}

fn hdr_tex(device: &wgpu::Device, label: &str, size: (u32, u32)) -> HdrTex {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    HdrTex { _tex: tex, view }
}

/// 8-bit UI chrome target with dual views:
/// - `unorm_view` (`Rgba8Unorm`) for sRGB-blended Rune UI rendering (`srgb_blend == true`)
/// - `srgb_view` (`Rgba8UnormSrgb`) for linear-blended Rune UI rendering (`srgb_blend == false`)
///   AND hardware sRGB->linear decode when sampled by `rune-light` (eliminates `base_lin` +
///   `text_lin` `Rgba16Float` targets and halves `base_raw`/`text_raw` from 8 B/px to 4 B/px).
struct UiSrgbTex {
    _tex: wgpu::Texture,
    unorm_view: wgpu::TextureView,
    srgb_view: wgpu::TextureView,
}

fn ui_srgb_tex(device: &wgpu::Device, label: &str, size: (u32, u32)) -> UiSrgbTex {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: UI_UNORM,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[UI_SRGB],
    });
    let unorm_view = tex.create_view(&wgpu::TextureViewDescriptor {
        format: Some(UI_UNORM),
        ..Default::default()
    });
    let srgb_view = tex.create_view(&wgpu::TextureViewDescriptor {
        format: Some(UI_SRGB),
        ..Default::default()
    });
    UiSrgbTex {
        _tex: tex,
        unorm_view,
        srgb_view,
    }
}

struct LightGpuResources {
    device_key: DeviceKey,
    alloc_size: (u32, u32),
    format: wgpu::TextureFormat,
    emit_size: (u32, u32),
    base_raw: UiSrgbTex,
    text_raw: UiSrgbTex,
    /// Lazily allocated ONLY when `srgb_blend == true` to un-premultiply -> linearize
    /// `text_raw.unorm_view` without darkening anti-aliased glyph edges (`base_raw` stays 8-bit).
    text_lin: Option<(HdrTex, wgpu::BindGroup)>,
    emission: HdrTex,
    /// Fingerprint of the last rendered half-res Pass C emission texture so UI-only/damping
    /// frames skip re-running `develop.wgsl`.
    last_emission_key: Option<u64>,
    light: LightRenderer,
}

impl LightGpuResources {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        device_key: DeviceKey,
        alloc_size: (u32, u32),
        format: wgpu::TextureFormat,
        ui: &mut rune::render::Renderer,
    ) -> Self {
        ui.add_format(device, UI_UNORM);
        ui.add_format(device, UI_SRGB);
        let emit_size = ((alloc_size.0 / 2).max(1), (alloc_size.1 / 2).max(1));
        let base_raw = ui_srgb_tex(device, "darkroom light base_raw", alloc_size);
        let text_raw = ui_srgb_tex(device, "darkroom light text_raw", alloc_size);
        let emission = hdr_tex(device, "darkroom photo emission", emit_size);
        let light = LightRenderer::new(
            device,
            queue,
            alloc_size.0.max(1),
            alloc_size.1.max(1),
            format,
        );

        Self {
            device_key,
            alloc_size,
            format,
            emit_size,
            base_raw,
            text_raw,
            text_lin: None,
            emission,
            last_emission_key: None,
            light,
        }
    }

    fn ensure_text_lin(
        &mut self,
        device: &wgpu::Device,
        pipe: &TextLinearizePipeline,
    ) -> &(HdrTex, wgpu::BindGroup) {
        self.text_lin.get_or_insert_with(|| {
            let tex = hdr_tex(device, "darkroom light text_lin", self.alloc_size);
            let bg = pipe.bind_source(device, &self.text_raw.unorm_view);
            (tex, bg)
        })
    }
}

fn begin_pass<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'e wgpu::TextureView,
    clear: Option<[f32; 4]>,
) -> wgpu::RenderPass<'e> {
    let load = clear.map_or(wgpu::LoadOp::Load, |c| {
        wgpu::LoadOp::Clear(wgpu::Color {
            r: f64::from(c[0]),
            g: f64::from(c[1]),
            b: f64::from(c[2]),
            a: f64::from(c[3]),
        })
    });
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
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
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

fn clamp_scissor(rect: [f32; 4], max_w: u32, max_h: u32) -> Option<(u32, u32, u32, u32)> {
    let x0 = rect[0].floor().clamp(0.0, max_w as f32) as u32;
    let y0 = rect[1].floor().clamp(0.0, max_h as f32) as u32;
    let x1 = (rect[0] + rect[2]).ceil().clamp(0.0, max_w as f32) as u32;
    let y1 = (rect[1] + rect[3]).ceil().clamp(0.0, max_h as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some((x0, y0, x1 - x0, y1 - y0))
    }
}

#[derive(Default)]
pub struct DarkroomCompositor {
    device_key: Option<DeviceKey>,
    gpu: Option<DevelopGpuResources>,
    light_gpu: Option<LightGpuResources>,
    text_lin_pipe: Option<TextLinearizePipeline>,
    light_rig: PhotoLightRig,
    /// Reusable per-frame scratch buffers avoiding 5 Vec allocs + memmove at 120 Hz.
    base_ui: Vec<Instance>,
    text_ui: Vec<Instance>,
    over_ui: Vec<Instance>,
    prims: Vec<Prim>,
    lights: Vec<rune_light::Light>,
    /// The finished backdrop, reused by frames that repeat the one before (see [`Plan`]).
    backdrop: BackdropInputs,
    backdrop_tex: Option<BackdropTexture>,
    drew_own: bool,
    animating: bool,
    stats: FrameStats,
}

fn find_photo_slot_rect(instances: &[Instance], marks: &[u32]) -> Option<[f32; 4]> {
    for (i, ins) in instances.iter().enumerate() {
        if ins.kind() == Some(Kind::Effect)
            && marks.get(i).copied().unwrap_or(0) == PHOTO_VIEWPORT_MARK
        {
            return Some(ins.rect);
        }
    }
    None
}

/// Identifies everything [`DevelopGpuResources::draw`] samples besides its uniforms: the photo,
/// curves, masks and profile by upload revision, creative layers by content.
fn photo_key(content_revision: u64, recipe: &darkrune_core::DevelopRecipe) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    content_revision.hash(&mut h);
    darkrune_engine::hash_creative_state(recipe, &mut h);
    h.finish()
}

/// Whether this frame's chrome can be compared with the last one's by its instances alone. Glyphs
/// or images still on their way to the GPU, and effects whose inputs live outside the instances,
/// are drawn in full instead.
fn chrome_is_comparable(f: &Frame<'_, AppState>) -> bool {
    let atlas = &f.rt.text.atlas;
    atlas.dirty.is_none()
        && atlas.pages.iter().all(|p| p.dirty.is_none())
        && !atlas.has_pending_fills()
        && f.rt.element_shaders().is_empty()
        && f.rt.layer_masks().is_empty()
        && f.rt.layer_motion_blurs().is_empty()
        && f.rt.layer_scroll_fade_blurs().is_empty()
        && f.rt.layer_drop_shadows().is_empty()
        && f.rt.backdrop_filters().is_empty()
        && f.rt.effect_backdrops().is_empty()
        && f.rt.presence_blur_cohort().is_empty()
}

/// The parts of [`BackdropScalars`] every path shares, before the photo and lighting ones.
fn chrome_scalars(
    f: &Frame<'_, AppState>,
    photo: u64,
    photo_uniforms: DevelopUniforms,
) -> BackdropScalars {
    let atlas = &f.rt.text.atlas;
    let images = &f.rt.images;
    BackdropScalars {
        device: f.device_key(),
        size: f.size,
        format: f.format,
        srgb_blend: f.srgb_blend(),
        clear: f.rt.clear_color(),
        fade_stops: f.rt.fade_stops(),
        spatial: {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            for n in f.rt.spatial_nodes() {
                (n.offset.map(f32::to_bits), n.opacity.to_bits(), n.meta).hash(&mut h);
                (n.clip.map(f32::to_bits), n.fade).hash(&mut h);
            }
            h.finish()
        },
        glyphs: [
            atlas.resets(),
            atlas.rasterized(),
            atlas.upload_gen,
            atlas.global_clock(),
        ],
        images: [
            images.atlas_id(),
            images.dirty_epoch(),
            images.full_sync_epoch(),
            images.layout_gen(),
        ],
        photo,
        photo_uniforms,
        photo_scissor: None,
        emission: 0,
        settings: None,
    }
}

impl DarkroomCompositor {
    #[cfg(test)]
    pub(crate) fn stats(&self) -> FrameStats {
        self.stats
    }

    /// Drops the cached backdrop and its texture.
    fn drop_backdrop(&mut self) -> bool {
        self.backdrop.invalidate();
        self.backdrop_tex.take().is_some()
    }

    /// The view this frame's backdrop is drawn into: the cache texture for [`Plan::Fill`] and
    /// [`Plan::Reuse`], or `None` for the window itself.
    fn backdrop_view(&mut self, f: &Frame<'_, AppState>, plan: Plan) -> Option<wgpu::TextureView> {
        if plan == Plan::Direct {
            return None;
        }
        let key = f.device_key();
        if !self
            .backdrop_tex
            .as_ref()
            .is_some_and(|t| t.matches(key, f.size, f.format))
        {
            self.backdrop_tex = Some(BackdropTexture::new(f.device, key, f.size, f.format));
        }
        self.backdrop_tex.as_ref().map(|t| t.view.clone())
    }

    fn blit_backdrop(&self, f: &mut Frame<'_, AppState>) {
        if let Some(tex) = &self.backdrop_tex {
            let mut pass = begin_pass(f.encoder, "backdrop blit", f.target, Some([0.0; 4]));
            tex.blit(&mut pass);
        }
    }

    /// Draws a view without a photograph (Settings, Export, the grid browser).
    fn render_plain_ui(&mut self, f: &mut Frame<'_, AppState>) {
        let plan = if chrome_is_comparable(f) {
            let scalars = chrome_scalars(f, 0, bytemuck::Zeroable::zeroed());
            self.backdrop.plan(scalars, &f.rt.instances, &[], &[], &[])
        } else {
            self.backdrop.invalidate();
            Plan::Direct
        };
        self.animating = false;
        self.drew_own = plan != Plan::Direct;
        let Some(view) = self.backdrop_view(f, plan) else {
            f.draw_ui();
            return;
        };
        if plan == Plan::Fill {
            f.prepare_ui();
            let clear = f.rt.clear_color();
            f.ui.draw_with(f.encoder, &view, clear, &mut |_, _| {});
        }
        self.blit_backdrop(f);
    }

    fn render_unlit(&mut self, f: &mut Frame<'_, AppState>, base_uniforms: DevelopUniforms) {
        if self.gpu.is_none() {
            self.drew_own = false;
            self.animating = false;
            f.draw_ui();
            return;
        }
        // Pre-upload develop uniforms via Rune's staging ring BEFORE `draw_with` opens a render
        // pass (`Shared::recording == 0`) so `uniform_buffer` never permanently pins in Metal.
        let mut pre_uniforms = base_uniforms;
        pre_uniforms.dims[0] = f.size.0 as f32;
        pre_uniforms.dims[1] = f.size.1 as f32;
        pre_uniforms.flags[3] = if f.srgb_blend() { 1.0 } else { 0.0 };

        let plan = if chrome_is_comparable(f) {
            let photo = photo_key(
                self.gpu.as_ref().unwrap().content_revision(),
                &f.rt.state.recipe,
            );
            let scalars = chrome_scalars(f, photo, pre_uniforms);
            self.backdrop.plan(scalars, &f.rt.instances, &[], &[], &[])
        } else {
            self.backdrop.invalidate();
            Plan::Direct
        };
        let cache_view = self.backdrop_view(f, plan);
        if plan == Plan::Reuse {
            self.blit_backdrop(f);
            self.drew_own = true;
            self.animating = false;
            return;
        }
        self.stats.photo += 1;
        let pre_uploaded = pre_uniforms.slot_rect[2] > 0.0 && pre_uniforms.slot_rect[3] > 0.0;
        if pre_uploaded {
            let uniform_buf = self.gpu.as_ref().unwrap().uniform_buffer();
            f.write_buffer(uniform_buf, 0, bytemuck::bytes_of(&pre_uniforms));
        }

        let gpu = self.gpu.as_mut().unwrap();
        let device = f.device;
        let queue = f.queue;
        let clear = f.rt.clear_color();
        f.prepare_ui();

        let mut drew_photo = false;
        let target = cache_view.as_ref().unwrap_or(f.target);
        f.ui.draw_with(f.encoder, target, clear, &mut |pass, site| {
            if site.mark != PHOTO_VIEWPORT_MARK {
                return;
            }
            drew_photo = true;
            let mut site_uniforms = base_uniforms;
            site_uniforms.slot_rect = [
                site.instance.rect[0] - site.origin[0],
                site.instance.rect[1] - site.origin[1],
                site.instance.rect[2],
                site.instance.rect[3],
            ];
            site_uniforms.dims[0] = site.size[0] as f32;
            site_uniforms.dims[1] = site.size[1] as f32;
            site_uniforms.flags[3] = if site.srgb_blend { 1.0 } else { 0.0 };
            if !pre_uploaded
                || bytemuck::bytes_of(&site_uniforms) != bytemuck::bytes_of(&pre_uniforms)
            {
                queue.write_buffer(gpu.uniform_buffer(), 0, bytemuck::bytes_of(&site_uniforms));
            }
            gpu.draw(device, site.format, pass);
        });
        if plan == Plan::Fill {
            self.blit_backdrop(f);
        }
        self.drew_own = drew_photo || plan == Plan::Fill;
        self.animating = false;
    }
}

impl Compositor<AppState> for DarkroomCompositor {
    fn render(&mut self, f: &mut Frame<'_, AppState>) {
        self.stats.frames += 1;
        f.rt.state.workspace.jiggle.reduced_motion = f.rt.reduced_motion();
        self.render_frame(f);
        self.stats.log();
    }

    fn animating(&self) -> bool {
        self.animating
    }

    fn draws_own(&self) -> bool {
        self.drew_own
    }

    fn partial_frames(&self) -> bool {
        true
    }

    fn release_gpu(&mut self) {
        self.gpu = None;
        self.light_gpu = None;
        self.text_lin_pipe = None;
        self.device_key = None;
        self.drop_backdrop();
        self.drew_own = false;
        self.animating = false;
        self.light_rig.reset();
    }

    /// At rest only the backdrop copy goes: the next repeated frame refills it for one blit. An
    /// unseen window also gives back the lighting targets, which take a visible moment to rebuild.
    fn trim_caches(&mut self, trim: CacheTrim) -> bool {
        let unseen = match trim {
            CacheTrim::Rest { all } | CacheTrim::MemoryWarning { all } => all,
            _ => return false,
        };
        let mut dropped = self.backdrop_tex.take().is_some();
        self.backdrop.texture_dropped();
        if unseen {
            dropped |= self.light_gpu.take().is_some();
            self.backdrop.invalidate();
        }
        dropped
    }
}

impl DarkroomCompositor {
    fn render_frame(&mut self, f: &mut Frame<'_, AppState>) {
        // Fast-path pure-UI modes (Settings, Export, Grid Browser) — release offscreen lighting
        // and creative HDR VRAM immediately so non-photo views stay lean.
        let photo_viewport_active = f.rt.state.slideshow.active
            || !(f.rt.state.show_settings
                || f.rt.state.show_export
                || f.rt.state.show_grid_browser);
        if !photo_viewport_active {
            let mut released_heavy = self.light_gpu.take().is_some();
            if let Some(gpu) = self.gpu.as_mut() {
                released_heavy |= gpu.release_idle_vram();
            }
            if released_heavy {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            self.light_rig.reset();
            f.effects_unchanged();
            self.render_plain_ui(f);
            return;
        }

        let key = f.device_key();
        if self.device_key != Some(key) {
            let had_prev = self.gpu.take().is_some() || self.light_gpu.take().is_some();
            self.text_lin_pipe = None;
            self.drop_backdrop();
            if had_prev {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            self.gpu = Some(DevelopGpuResources::new(f.device));
            self.light_rig.reset();
            self.device_key = Some(key);
        }

        let Some(gpu) = self.gpu.as_mut() else {
            self.drew_own = false;
            self.animating = false;
            f.draw_ui();
            return;
        };

        // Upload linear Rgba16Float photo texture once per image generation, 256x1 curve LUT
        // when tone curves change, 33x33x33 Rgba16Float camera profile 3D LUT when profile
        // changes (O(1) Arc::ptr_eq cache), and lazy 2048x2048 R8Unorm layer mask atlas.
        let generation = f.rt.state.image_generation;
        gpu.ensure_image_uploaded(f.device, f.queue, generation, &f.rt.state.image);
        gpu.ensure_curve_lut_uploaded(f.queue, &f.rt.state.recipe);
        let profile_lut_present = gpu.ensure_profile_lut_uploaded_cached(
            f.queue,
            &f.rt.state.recipe,
            f.rt.state.user_profiles.len() as u64,
        );
        gpu.ensure_layer_masks_uploaded(f.queue, &f.rt.state.recipe);

        let image_size = gpu.image_size();
        let native_size = f.rt.state.active_image_native_dims.unwrap_or(image_size);
        let srgb_blend = f.srgb_blend();
        let slot_rect_hint = find_photo_slot_rect(&f.rt.instances, &f.rt.marks).unwrap_or([0.0; 4]);
        let base_uniforms = DevelopUniforms::build_with_profile_active(
            slot_rect_hint,
            [f.size.0, f.size.1],
            image_size,
            &f.rt.state.camera,
            &f.rt.state.recipe,
            srgb_blend,
            profile_lut_present,
        )
        .with_native_dims(native_size);
        gpu.prepare_creative_passes(
            f.device,
            f.queue,
            f.encoder,
            generation,
            &f.rt.state.recipe,
            &base_uniforms,
            None,
        );

        let lighting_mode = f.rt.state.appearance.ambient_lighting;
        let want_lighting = lighting_mode.is_enabled()
            && !f.rt.state.slideshow.active
            && f.size.0 > 0
            && f.size.1 > 0;

        if !want_lighting {
            if self.light_gpu.take().is_some() {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            self.light_rig.reset();
            self.render_unlit(f, base_uniforms);
            return;
        }

        // Partition Rune's painter stream into:
        // - `base_ui`: non-glyph lit chrome (balanced KIND_LAYER..KIND_LAYER_END subtrees stay intact)
        // - `text_ui`: top-level chrome glyphs (composited through rune-light's TextPolicy)
        // - `over_ui`: viewport HUDs + top-level overlays (drawn on top with full backdrop_blur & layers)
        let inst = &f.rt.instances;
        let marks = &f.rt.marks;
        let scale = f.rt.env.scale;
        let dark = f.rt.state.appearance.resolve_dark(f.rt.env.system_dark);
        let shadow_mode = f.rt.state.appearance.ambient_shadows;

        let overlay_start = marks
            .iter()
            .position(|&m| mark_role(m) == LightRole::Overlay)
            .unwrap_or(inst.len());

        self.base_ui.clear();
        self.text_ui.clear();
        self.over_ui.clear();
        self.prims.clear();
        // Reserve slot 0 for the photo GI hint so we never call O(N) `prims.insert(0, ...)`.
        self.prims
            .push(Prim::from_rune([0.0; 4], [0.0; 4]).gi_hint());
        let mut photo_slot: Option<Instance> = None;
        let mut prim_stack = PrimStack::default();

        // Track layer nesting so we never split glyphs or effects across a KIND_LAYER boundary,
        // while still extracting light-catching primitives from upright, visible layers (such as
        // `.clip_rounded` capsule sliders partially scrolled at the top/bottom inspector edge).
        let mut chrome_layers: Vec<(f32, bool, [f32; 4])> = Vec::new();
        let mut hud_layer_depth: u32 = 0;
        let mut chrome_has_unsupported = false;

        for (i, ins) in inst[..overlay_start].iter().enumerate() {
            let m = marks.get(i).copied().unwrap_or(0);
            let role = mark_role(m);
            let kind = ins.kind();

            // Route floating viewport HUD pills, vector guides, and pinned markers above the photo.
            if hud_layer_depth > 0 || (chrome_layers.is_empty() && role == LightRole::ViewportHud) {
                if kind == Some(Kind::Layer) {
                    hud_layer_depth += 1;
                } else if kind == Some(Kind::LayerEnd) {
                    hud_layer_depth = hud_layer_depth.saturating_sub(1);
                }
                self.over_ui.push(*ins);
                continue;
            }

            if kind == Some(Kind::Effect) {
                if role == LightRole::PhotoSlot {
                    photo_slot = Some(*ins);
                }
                continue;
            }

            if kind == Some(Kind::BackdropBlur) {
                chrome_has_unsupported = true;
                break;
            }

            if kind == Some(Kind::Layer) {
                let (parent_op, parent_turned, parent_clip) = chrome_layers
                    .last()
                    .copied()
                    .unwrap_or((1.0, false, NO_CLIP));
                let eff_op = parent_op * ins.fill[3].clamp(0.0, 1.0);
                let eff_turned = parent_turned || ins.border[1].abs() > MAX_LIT_TURN;
                let eff_clip = intersect_clip_rects(parent_clip, ins.clip);
                chrome_layers.push((eff_op, eff_turned, eff_clip));
                self.base_ui.push(*ins);
                continue;
            }
            if kind == Some(Kind::LayerEnd) {
                let _ = chrome_layers.pop();
                self.base_ui.push(*ins);
                continue;
            }

            if let Some(&(eff_op, eff_turned, eff_clip)) = chrome_layers.last() {
                // Keep isolated layer subtrees atomic (never split glyphs out of a layer),
                // but still emit light-catching prims for upright, visible controls/cards.
                self.base_ui.push(*ins);
                if !eff_turned
                    && eff_op >= 0.35
                    && !is_glyph(ins)
                    && let Some(p) = instance_to_prim(
                        ins,
                        mark_material(m),
                        scale,
                        srgb_blend,
                        dark,
                        shadow_mode,
                        eff_op,
                        eff_clip,
                        &mut prim_stack,
                    )
                {
                    self.prims.push(p);
                }
                continue;
            }

            if is_glyph(ins) {
                self.text_ui.push(*ins);
            } else {
                self.base_ui.push(*ins);
                if let Some(p) = instance_to_prim(
                    ins,
                    mark_material(m),
                    scale,
                    srgb_blend,
                    dark,
                    shadow_mode,
                    1.0,
                    NO_CLIP,
                    &mut prim_stack,
                ) {
                    self.prims.push(p);
                }
            }
        }

        // Append all top-level overlays verbatim (preserving layers, transitions, and backdrop blurs).
        if overlay_start < inst.len() {
            self.over_ui.extend_from_slice(&inst[overlay_start..]);
        }

        let Some(slot_inst) = photo_slot else {
            self.render_unlit(f, base_uniforms);
            return;
        };
        if chrome_has_unsupported || !chrome_layers.is_empty() || hud_layer_depth != 0 {
            self.render_unlit(f, base_uniforms);
            return;
        }

        // Compute the exact fitted photograph rectangle in output device pixels.
        let photo_rect = compute_photo_frame_rect(
            slot_inst.rect,
            image_size,
            &f.rt.state.recipe,
            &f.rt.state.camera,
        );

        // Overwrite reserved slot 0 with the photo GI hint (zero O(N) shift).
        self.prims[0] = Prim::from_rune(photo_rect, [0.0; 4]).gi_hint();

        // Update cached + smoothly damped directional photo lights reusing `compiled_recipe`.
        let headless = rune::tooling::is_headless();
        let snap_instant = headless || f.rt.reduced_motion() || crate::power::low_power_mode();
        self.light_rig.update_compiled(
            generation,
            &f.rt.state.image,
            &f.rt.state.recipe,
            Some(&f.rt.state.compiled_recipe),
            &f.rt.state.camera,
            &base_uniforms,
            f.dt,
            snap_instant,
        );
        self.light_rig.build_lights_into(
            &mut self.lights,
            photo_rect,
            scale,
            lighting_mode,
            dark,
            f.rt.state.show_filmstrip,
            f.rt.state.workspace.config.inspector_side,
        );
        let mut settings = lighting_settings(lighting_mode, shadow_mode, dark, photo_rect);
        settings.time = if headless { 0.0 } else { f.rt.t as f32 };

        // Ensure offscreen lighting textures and LightRenderer cover `f.size` using 128px
        // bucketed allocations (grow-only during resize drags, hysteresis shrink) so window
        // resizing never triggers per-frame pipeline + target rebuild storms.
        let rebuild_light = self.light_gpu.as_ref().is_none_or(|lg| {
            lg.device_key != key
                || lg.format != f.format
                || should_rebuild_light_resources(lg.alloc_size, f.size)
        });
        if rebuild_light {
            if self.light_gpu.take().is_some() {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            let alloc_size = bucket_light_alloc_size(f.size);
            self.light_gpu = Some(LightGpuResources::new(
                f.device, f.queue, key, alloc_size, f.format, f.ui,
            ));
        }
        let light_gpu = self.light_gpu.as_mut().unwrap();
        let gpu = self.gpu.as_mut().unwrap();

        let (alloc_w, alloc_h) = light_gpu.alloc_size;
        let (ew, eh) = light_gpu.emit_size;
        let sx = ew as f32 / alloc_w.max(1) as f32;
        let sy = eh as f32 / alloc_h.max(1) as f32;
        let mut emit_uniforms = base_uniforms;
        emit_uniforms.slot_rect = [
            slot_inst.rect[0] * sx,
            slot_inst.rect[1] * sy,
            slot_inst.rect[2] * sx,
            slot_inst.rect[3] * sy,
        ];
        emit_uniforms.dims[0] = ew as f32;
        emit_uniforms.dims[1] = eh as f32;
        emit_uniforms.flags[3] = 0.0; // Pure linear radiance!
        emit_uniforms.overlay_flags = [0.0; 4]; // Exclude diagnostic grids/warnings from ambient light
        emit_uniforms.viewport_extra[1] = 0.0; // Exclude loupe chrome from ambient light
        let emit_scissor_rect = if f.rt.state.camera.rotation_deg.abs() <= 0.01 {
            [
                photo_rect[0] * sx,
                photo_rect[1] * sy,
                photo_rect[2] * sx,
                photo_rect[3] * sy,
            ]
        } else {
            emit_uniforms.slot_rect
        };
        let emit_scissor = clamp_scissor(emit_scissor_rect, ew, eh);
        let photo = photo_key(gpu.content_revision(), &f.rt.state.recipe);
        let emit_key = {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            photo.hash(&mut h);
            (ew, eh).hash(&mut h);
            emit_scissor.hash(&mut h);
            bytemuck::bytes_of(&emit_uniforms).hash(&mut h);
            h.finish()
        };

        let mut final_uniforms = base_uniforms;
        final_uniforms.slot_rect = slot_inst.rect;
        final_uniforms.dims[0] = f.size.0 as f32;
        final_uniforms.dims[1] = f.size.1 as f32;
        final_uniforms.flags[3] = if srgb_blend { 1.0 } else { 0.0 };
        let use_tight_scissor = f.rt.state.camera.rotation_deg.abs() <= 0.01
            && !f.rt.state.camera.crop_mode
            && !f.rt.state.camera.loupe_enabled;
        let draw_rect = if use_tight_scissor {
            let x0 = (photo_rect[0] - 1.5).max(slot_inst.rect[0]);
            let y0 = (photo_rect[1] - 1.5).max(slot_inst.rect[1]);
            let x1 =
                (photo_rect[0] + photo_rect[2] + 1.5).min(slot_inst.rect[0] + slot_inst.rect[2]);
            let y1 =
                (photo_rect[1] + photo_rect[3] + 1.5).min(slot_inst.rect[1] + slot_inst.rect[3]);
            [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
        } else {
            slot_inst.rect
        };

        // Everything the backdrop depends on is known here: decide whether to draw it at all.
        let scalars = BackdropScalars {
            photo_scissor: clamp_scissor(draw_rect, f.size.0, f.size.1),
            emission: emit_key,
            settings: Some(settings_key(&settings)),
            ..chrome_scalars(f, photo, final_uniforms)
        };
        let plan = if chrome_is_comparable(f) {
            self.backdrop.plan(
                scalars,
                &self.base_ui,
                &self.text_ui,
                &self.prims,
                &self.lights,
            )
        } else {
            self.backdrop.invalidate();
            Plan::Direct
        };
        let cache_view = self.backdrop_view(f, plan);
        let light_gpu = self.light_gpu.as_mut().unwrap();
        let gpu = self.gpu.as_mut().unwrap();

        // 1. Upload partitioned UI lists & encode any isolated layers. A reused backdrop needs only
        //    what is drawn on top of it.
        let clear = f.rt.clear_color();
        let (base_list, text_list): (&[Instance], &[Instance]) = if plan == Plan::Reuse {
            (&[], &[])
        } else {
            (&self.base_ui, &self.text_ui)
        };
        let ranges = f.prepare_ui_lists(&[base_list, text_list, &self.over_ui]);
        f.ui.encode_layers(f.encoder);
        if plan == Plan::Reuse {
            self.blit_backdrop(f);
            self.draw_over_ui(f, ranges[2].clone());
            return;
        }
        let target = cache_view.as_ref().unwrap_or(f.target);

        // 2. Pass A: draw non-glyph UI chrome (`base_raw`) and glyph chrome (`text_raw`) into
        //    8-bit sRGB-backed targets (viewport + scissor locked to exact `f.size` inside the
        //    bucketed `alloc_size` texture so UI coordinates map 1:1 to output pixels).
        //    `base_raw` clears opaque so sampling `srgb_view` is always exact in both modes.
        let clear_a = clear[3].max(1e-4);
        let base_clear = [
            clear[0] / clear_a,
            clear[1] / clear_a,
            clear[2] / clear_a,
            1.0,
        ];
        let (ui_render_format, base_render_view, text_render_view) = if srgb_blend {
            (
                UI_UNORM,
                &light_gpu.base_raw.unorm_view,
                &light_gpu.text_raw.unorm_view,
            )
        } else {
            (
                UI_SRGB,
                &light_gpu.base_raw.srgb_view,
                &light_gpu.text_raw.srgb_view,
            )
        };
        {
            let mut pass = begin_pass(
                f.encoder,
                "light base_raw",
                base_render_view,
                Some(base_clear),
            );
            pass.set_viewport(0.0, 0.0, f.size.0 as f32, f.size.1 as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, f.size.0, f.size.1);
            f.ui.draw_range(&mut pass, ui_render_format, ranges[0].clone());
        }
        {
            let mut pass = begin_pass(
                f.encoder,
                "light text_raw",
                text_render_view,
                Some([0.0; 4]),
            );
            pass.set_viewport(0.0, 0.0, f.size.0 as f32, f.size.1 as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, f.size.0, f.size.1);
            f.ui.draw_range(&mut pass, ui_render_format, ranges[1].clone());
        }

        // 3. Pass B (ONLY when `srgb_blend == true`): un-premultiply -> sRGB-to-linear ->
        //    re-premultiply `text_raw.unorm_view` into `text_lin` (`Rgba16Float`) so transparent
        //    anti-aliased glyph edges compute `lin(c) * a` instead of hardware `lin(c * a)`.
        if srgb_blend {
            let pipe = self
                .text_lin_pipe
                .get_or_insert_with(|| TextLinearizePipeline::new(f.device));
            let (text_lin_tex, text_lin_bg) = light_gpu.ensure_text_lin(f.device, pipe);
            let mut pass = begin_pass(
                f.encoder,
                "light text_lin",
                &text_lin_tex.view,
                Some([0.0; 4]),
            );
            pass.set_scissor_rect(0, 0, f.size.0, f.size.1);
            pass.set_pipeline(&pipe.pipeline);
            pass.set_bind_group(0, text_lin_bg, &[]);
            pass.draw(0..3, 0..1);
        }

        // 4. Pass C: render the live GPU-graded photograph in pure linear light into half-res `emission`
        //    ONLY when image/grade/camera/scissor actually changed (skips Pass C on UI hover/scroll
        //    and ~35 light-rig damping frames). Scale against `light_gpu.alloc_size` (matching
        //    `rune-light`'s `F.sf.xy` UV divisor in `gi.wgsl`) so emission aligns pixel-exact even
        //    when `alloc_size > f.size`.
        if light_gpu.last_emission_key != Some(emit_key) {
            self.stats.emission += 1;
            f.write_buffer(gpu.uniform_buffer(), 0, bytemuck::bytes_of(&emit_uniforms));
            let mut pass = begin_pass(
                f.encoder,
                "photo emission",
                &light_gpu.emission.view,
                Some([0.0; 4]),
            );
            if let Some((x, y, w, h)) = emit_scissor {
                pass.set_scissor_rect(x, y, w, h);
                gpu.draw(f.device, HDR, &mut pass);
            }
            light_gpu.last_emission_key = Some(emit_key);
        }

        // 5. Pass D: run rune-light (surface bevel g-buffer, analytic SDF, half-res contact-hardening
        //    shadows, 5-cascade 2D Radiance Cascades GI from `emission`, and full-res composite) -> f.target!
        self.stats.lit += 1;
        let base_view = &light_gpu.base_raw.srgb_view;
        let text_view = if srgb_blend {
            &light_gpu.text_lin.as_ref().unwrap().0.view
        } else {
            &light_gpu.text_raw.srgb_view
        };
        let lit_ok = light_gpu.light.render(
            f.device,
            f.queue,
            f.encoder,
            &LightScene {
                prims: &self.prims,
                lights: &self.lights,
                settings,
                emission: Some(&light_gpu.emission.view),
            },
            base_view,
            text_view,
            target,
        );
        if !lit_ok {
            self.backdrop.invalidate();
            self.render_unlit(f, base_uniforms);
            return;
        }

        // 6. Pass E: composite the 100% untouched, color-accurate graded photograph directly into
        //    `f.target`. Scissor tightly to `photo_rect` (+1px studio hairline) when unrotated and
        //    without crop/loupe overlays so the surrounding canvas matte retains the real-time
        //    2D Radiance Cascades ambient halo!
        self.stats.photo += 1;
        f.write_buffer(gpu.uniform_buffer(), 0, bytemuck::bytes_of(&final_uniforms));
        if let Some((x, y, w, h)) = scalars.photo_scissor {
            let mut pass = begin_pass(f.encoder, "photo color-accurate", target, None);
            {
                pass.set_scissor_rect(x, y, w, h);
                gpu.draw(f.device, f.format, &mut pass);
            }
        }

        if plan == Plan::Fill {
            self.blit_backdrop(f);
        }
        self.draw_over_ui(f, ranges[2].clone());
    }

    /// Pass F: draws floating viewport HUDs and top-level overlays on top of the finished backdrop
    /// with full working `backdrop_blur` and isolated layer transitions.
    fn draw_over_ui(&mut self, f: &mut Frame<'_, AppState>, range: std::ops::Range<u32>) {
        if !range.is_empty() {
            f.ui.draw_target_range_with(
                f.encoder,
                f.target,
                f.format,
                wgpu::LoadOp::Load,
                range,
                &mut |_, _| {},
            );
        }
        self.drew_own = true;
        self.animating = self.light_rig.animating();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_alloc_bucketing_avoids_per_pixel_resize_rebuilds() {
        let initial = bucket_light_alloc_size((1440, 900));
        assert_eq!(initial, (1536, 1024));

        // Dragging pixel-by-pixel within the 128px bucket must NOT trigger a rebuild.
        for delta in 0..=96 {
            assert!(
                !should_rebuild_light_resources(initial, (1440 + delta, 900 + delta)),
                "delta {delta} inside bucket should reuse LightGpuResources"
            );
        }

        // Crossing above the bucket forces a single grow rebuild.
        assert!(should_rebuild_light_resources(initial, (1537, 900)));
        assert_eq!(bucket_light_alloc_size((1537, 900)), (1664, 1024));

        // Small shrinks stay inside hysteresis (zero thrashing).
        assert!(!should_rebuild_light_resources(initial, (1300, 800)));

        // Large shrinks (> LIGHT_SHRINK_HYSTERESIS below bucket) reclaim VRAM.
        assert!(should_rebuild_light_resources((3840, 2176), (1440, 900)));
    }
}
