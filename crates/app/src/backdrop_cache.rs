//! Reuses the finished window backdrop (lit chrome, text and graded photograph) while nothing in it
//! changes, so moving the pointer over a resting window costs one blit instead of every light pass.
//!
//! A frame is compared with the one before it by value, not by hash: the painter's instances,
//! light primitives and lights, plus [`BackdropScalars`] for everything else that reaches a pixel.
//! The first repeat of a frame is drawn into the cache texture and later repeats only blit it, so
//! a frame that differs from its neighbours (a drag, a scroll) pays nothing extra.

use darkrune_engine::DevelopUniforms;
use rune::compose::DeviceKey;
use rune::render::Instance;
use rune_light::{Light, Prim, Settings};

/// `rune-light` settings as comparable bits. `Settings::time` is left out: no shader reads it.
pub type SettingsKey = [u32; 20];

pub fn settings_key(s: &Settings) -> SettingsKey {
    // Destructured without `..` so a field Rune adds later fails to compile here instead of
    // silently going missing from the key.
    let Settings {
        ambient,
        exposure,
        text,
        gi,
        background_gloss,
        background_roughness,
        contact_ao,
        rim,
        shafts_over,
        albedo_floor,
        seed,
        time: _,
    } = *s;
    let rune_light::TextPolicy {
        floor,
        ceiling,
        lit,
        specular,
    } = text;
    let gi = gi.map_or([-1.0; 5], |g| {
        let rune_light::Gi {
            strength,
            air,
            bounce,
            absorption,
            emission,
        } = g;
        [strength, air, bounce, absorption, emission]
    });
    [
        ambient[0],
        ambient[1],
        ambient[2],
        exposure,
        floor,
        ceiling,
        lit,
        specular,
        gi[0],
        gi[1],
        gi[2],
        gi[3],
        gi[4],
        background_gloss,
        background_roughness,
        contact_ao,
        rim,
        shafts_over,
        albedo_floor,
        seed,
    ]
    .map(f32::to_bits)
}

/// Every input to the backdrop besides its instances, primitives and lights.
#[derive(Clone, Copy)]
pub struct BackdropScalars {
    pub device: DeviceKey,
    pub size: (u32, u32),
    pub format: wgpu::TextureFormat,
    pub srgb_blend: bool,
    pub clear: [f32; 4],
    pub fade_stops: [f32; 2],
    /// Hash of the scroll offsets, clips and fades instances point into (`Runtime::spatial_nodes`).
    pub spatial: u64,
    /// Counters that move when glyphs already referenced by an instance change in the atlas.
    pub glyphs: [u64; 4],
    /// Counters that move when an image already referenced by an instance changes in place.
    pub images: [u64; 4],
    /// Photo pixels, curves, masks, profile and creative layers (`DarkroomCompositor::photo_key`).
    pub photo: u64,
    pub photo_uniforms: DevelopUniforms,
    pub photo_scissor: Option<(u32, u32, u32, u32)>,
    /// Half-resolution light emission, or `0` when drawn without lighting.
    pub emission: u64,
    /// `None` when drawn without lighting.
    pub settings: Option<SettingsKey>,
}

impl PartialEq for BackdropScalars {
    fn eq(&self, o: &Self) -> bool {
        let Self {
            device,
            size,
            format,
            srgb_blend,
            clear,
            fade_stops,
            spatial,
            glyphs,
            images,
            photo,
            photo_uniforms,
            photo_scissor,
            emission,
            settings,
        } = self;
        *device == o.device
            && *size == o.size
            && *format == o.format
            && *srgb_blend == o.srgb_blend
            && clear.map(f32::to_bits) == o.clear.map(f32::to_bits)
            && fade_stops.map(f32::to_bits) == o.fade_stops.map(f32::to_bits)
            && *spatial == o.spatial
            && *glyphs == o.glyphs
            && *images == o.images
            && *photo == o.photo
            && bytemuck::bytes_of(photo_uniforms) == bytemuck::bytes_of(&o.photo_uniforms)
            && *photo_scissor == o.photo_scissor
            && *emission == o.emission
            && *settings == o.settings
    }
}

/// How to produce the backdrop of the current frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Something changed: draw straight into the window.
    Direct,
    /// The same frame again: draw it into the cache texture, then blit.
    Fill,
    /// The cache texture already holds this frame: only blit.
    Reuse,
}

/// The last frame's inputs, and whether the cache texture holds the picture they produce.
#[derive(Default)]
pub struct BackdropInputs {
    scalars: Option<BackdropScalars>,
    base_ui: Vec<Instance>,
    text_ui: Vec<Instance>,
    prims: Vec<Prim>,
    lights: Vec<Light>,
    filled: bool,
}

fn store<T: Copy>(dst: &mut Vec<T>, src: &[T]) {
    dst.clear();
    dst.extend_from_slice(src);
}

impl BackdropInputs {
    /// Compares this frame with the last one and records it.
    pub fn plan(
        &mut self,
        scalars: BackdropScalars,
        base_ui: &[Instance],
        text_ui: &[Instance],
        prims: &[Prim],
        lights: &[Light],
    ) -> Plan {
        let bytes = |a: &[Instance], b: &[Instance]| {
            bytemuck::cast_slice::<_, u8>(a) == bytemuck::cast_slice::<_, u8>(b)
        };
        let same = self.scalars.as_ref() == Some(&scalars)
            && bytes(&self.base_ui, base_ui)
            && bytes(&self.text_ui, text_ui)
            && self.prims == prims
            && self.lights == lights;
        if same {
            return if std::mem::replace(&mut self.filled, true) {
                Plan::Reuse
            } else {
                Plan::Fill
            };
        }
        self.scalars = Some(scalars);
        store(&mut self.base_ui, base_ui);
        store(&mut self.text_ui, text_ui);
        store(&mut self.prims, prims);
        store(&mut self.lights, lights);
        self.filled = false;
        Plan::Direct
    }

    /// Forgets the last frame, so the next one is drawn in full.
    pub fn invalidate(&mut self) {
        self.scalars = None;
        self.filled = false;
    }

    /// The cache texture is gone, but the last frame's inputs still stand.
    pub fn texture_dropped(&mut self) {
        self.filled = false;
    }
}

const BLIT_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(src_tex, vec2<i32>(pos.xy), 0);
}
"#;

/// The cache texture and the pipeline that copies it to the window, texel for texel.
pub struct BackdropTexture {
    key: (DeviceKey, (u32, u32), wgpu::TextureFormat),
    pub view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl BackdropTexture {
    pub fn matches(
        &self,
        device: DeviceKey,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> bool {
        self.key == (device, size, format)
    }

    pub fn new(
        device: &wgpu::Device,
        device_key: DeviceKey,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("darkroom backdrop cache"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("darkroom backdrop bgl"),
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("darkroom backdrop bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("darkroom backdrop shader"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("darkroom backdrop layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("darkroom backdrop pipeline"),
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
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            key: (device_key, size, format),
            view,
            bind_group,
            pipeline,
        }
    }

    pub fn blit(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
