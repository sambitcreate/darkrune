//! Rune `Compositor<AppState>` hosting our single-pass linear `Rgba16Float` WGSL develop shader
//! and real-time image-emitting `rune-light` 2D Radiance Cascades GI + directional bevel lighting.

use rune::compose::{Compositor, DeviceKey, Frame, is_glyph};
use rune::render::{Instance, KIND_RECT, Kind};
use rune_editor_engine::{DevelopGpuResources, DevelopUniforms};
use rune_light::{LightRenderer, Prim, Scene as LightScene};

use crate::photo_light::PhotoLightRig;
use crate::state::{AppState, PHOTO_VIEWPORT_MARK};
use crate::ui::lighting::{
    LightRole, compute_photo_frame_rect, instance_to_prim, lighting_settings, mark_material,
    mark_role,
};

const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const UI_UNORM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const UI_SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Debounce window (seconds) before rebuilding `LightGpuResources` after live window drag-resize,
/// preventing 3× Metal VRAM spikes while old resize targets are still in flight.
const LIGHT_RESIZE_DEBOUNCE_SECS: f64 = 0.12;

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
    size: (u32, u32),
    format: wgpu::TextureFormat,
    emit_size: (u32, u32),
    base_raw: UiSrgbTex,
    text_raw: UiSrgbTex,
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
        size: (u32, u32),
        format: wgpu::TextureFormat,
        ui: &mut rune::render::Renderer,
    ) -> Self {
        ui.add_format(device, UI_UNORM);
        ui.add_format(device, UI_SRGB);
        let emit_size = ((size.0 / 2).max(1), (size.1 / 2).max(1));
        let base_raw = ui_srgb_tex(device, "darkroom light base_raw", size);
        let text_raw = ui_srgb_tex(device, "darkroom light text_raw", size);
        let emission = hdr_tex(device, "darkroom photo emission", emit_size);
        let light = LightRenderer::new(device, queue, size.0.max(1), size.1.max(1), format);

        Self {
            device_key,
            size,
            format,
            emit_size,
            base_raw,
            text_raw,
            emission,
            last_emission_key: None,
            light,
        }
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
    light_rig: PhotoLightRig,
    last_seen_size: (u32, u32),
    resize_settle_until: f64,
    /// Reusable per-frame scratch buffers avoiding 5 Vec allocs + memmove at 120 Hz.
    base_ui: Vec<Instance>,
    text_ui: Vec<Instance>,
    over_ui: Vec<Instance>,
    prims: Vec<Prim>,
    lights: Vec<rune_light::Light>,
    drew_own: bool,
    animating: bool,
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

impl DarkroomCompositor {
    fn render_unlit(
        &mut self,
        f: &mut Frame<'_, AppState>,
        base_uniforms: DevelopUniforms,
        keep_animating: bool,
    ) {
        if self.gpu.is_none() {
            self.drew_own = false;
            self.animating = keep_animating;
            f.draw_ui();
            return;
        }
        // Pre-upload develop uniforms via Rune's staging ring BEFORE `draw_with` opens a render
        // pass (`Shared::recording == 0`) so `uniform_buffer` never permanently pins in Metal.
        let mut pre_uniforms = base_uniforms;
        pre_uniforms.dims[0] = f.size.0 as f32;
        pre_uniforms.dims[1] = f.size.1 as f32;
        pre_uniforms.flags[3] = if f.srgb_blend() { 1.0 } else { 0.0 };
        let pre_uploaded = pre_uniforms.slot_rect[2] > 0.0 && pre_uniforms.slot_rect[3] > 0.0;
        if pre_uploaded {
            let uniform_buf = self.gpu.as_ref().unwrap().uniform_buffer();
            f.write_buffer(uniform_buf, 0, bytemuck::bytes_of(&pre_uniforms));
        }

        let gpu = self.gpu.as_mut().unwrap();
        let device = f.device;
        let queue = f.queue;
        let clear = f.rt.clear_color();
        f.ui.set_fade_stops(f.rt.fade_stops());
        f.ui.prepare(device, queue, &mut f.rt.text.atlas, &f.rt.instances, f.size);

        let mut drew_photo = false;
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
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
        self.drew_own = drew_photo;
        self.animating = keep_animating;
    }
}

impl Compositor<AppState> for DarkroomCompositor {
    fn render(&mut self, f: &mut Frame<'_, AppState>) {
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
            self.last_seen_size = f.size;
            self.resize_settle_until = 0.0;
            self.light_rig.reset();
            self.drew_own = false;
            self.animating = false;
            f.draw_ui();
            return;
        }

        let key = f.device_key();
        if self.device_key != Some(key) {
            let had_prev = self.gpu.take().is_some() || self.light_gpu.take().is_some();
            if had_prev {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            self.gpu = Some(DevelopGpuResources::new(f.device));
            self.light_rig.reset();
            self.last_seen_size = f.size;
            self.resize_settle_until = 0.0;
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
        );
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
            self.last_seen_size = f.size;
            self.resize_settle_until = 0.0;
            self.light_rig.reset();
            self.render_unlit(f, base_uniforms, false);
            return;
        }

        // Debounce `LightGpuResources` reallocation during live window drag-resize so we never
        // allocate 3× full-window Metal target sets while prior resize frames are still in flight.
        let headless = rune::tooling::is_headless();
        if self.last_seen_size == (0, 0) {
            self.last_seen_size = f.size;
        } else if !headless && f.size != self.last_seen_size {
            self.last_seen_size = f.size;
            if self.light_gpu.take().is_some() {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            self.resize_settle_until = f.rt.t + LIGHT_RESIZE_DEBOUNCE_SECS;
            self.render_unlit(f, base_uniforms, true);
            return;
        } else if !headless && f.rt.t < self.resize_settle_until {
            self.render_unlit(f, base_uniforms, true);
            return;
        }

        // Partition Rune's painter stream into:
        // - `base_ui`: non-glyph lit chrome (balanced KIND_LAYER..KIND_LAYER_END subtrees stay intact)
        // - `text_ui`: top-level chrome glyphs (composited through rune-light's TextPolicy)
        // - `over_ui`: viewport HUDs + top-level overlays (drawn on top with full backdrop_blur & layers)
        let inst = &f.rt.instances;
        let marks = &f.rt.marks;
        let scale = f.rt.env.scale;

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
        let mut last_card_rect: Option<[f32; 4]> = None;

        // Track layer nesting so we never split glyphs or effects across a KIND_LAYER boundary.
        let mut chrome_layer_depth: u32 = 0;
        let mut hud_layer_depth: u32 = 0;
        let mut chrome_has_unsupported = false;

        for (i, ins) in inst[..overlay_start].iter().enumerate() {
            let m = marks.get(i).copied().unwrap_or(0);
            let role = mark_role(m);
            let kind = ins.kind();

            // Route floating viewport HUD pills, vector guides, and pinned markers above the photo.
            if hud_layer_depth > 0 || (chrome_layer_depth == 0 && role == LightRole::ViewportHud) {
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
                chrome_layer_depth += 1;
                self.base_ui.push(*ins);
                continue;
            }
            if kind == Some(Kind::LayerEnd) {
                chrome_layer_depth = chrome_layer_depth.saturating_sub(1);
                self.base_ui.push(*ins);
                continue;
            }

            if chrome_layer_depth > 0 {
                // Keep isolated layer subtrees (e.g., dimmed rejected filmstrip cards) atomic.
                self.base_ui.push(*ins);
                continue;
            }

            if is_glyph(ins) {
                self.text_ui.push(*ins);
            } else {
                self.base_ui.push(*ins);
                if ins.params[1] == KIND_RECT
                    && let Some(p) = instance_to_prim(
                        ins,
                        mark_material(m),
                        scale,
                        srgb_blend,
                        &mut last_card_rect,
                    )
                {
                    self.prims.push(p);
                }
            }
        }

        // Append all top-level overlays verbatim (preserving layers, transitions, and backdrop blurs).
        if overlay_start < inst.len() {
            self.over_ui.extend_from_slice(&inst[overlay_start..]);
        }

        let Some(slot_inst) = photo_slot else {
            self.render_unlit(f, base_uniforms, false);
            return;
        };
        if chrome_has_unsupported || chrome_layer_depth != 0 || hud_layer_depth != 0 {
            self.render_unlit(f, base_uniforms, false);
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
        let dark = f.rt.state.appearance.resolve_dark(f.rt.env.system_dark);
        let snap_instant = rune::tooling::is_headless();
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
        let mut settings = lighting_settings(lighting_mode, dark, photo_rect);
        settings.time = if snap_instant { 0.0 } else { f.rt.t as f32 };

        // Ensure offscreen lighting textures and LightRenderer match current device/size/format,
        // retiring old Metal targets before creating new ones.
        let rebuild_light = self
            .light_gpu
            .as_ref()
            .is_none_or(|lg| lg.device_key != key || lg.size != f.size || lg.format != f.format);
        if rebuild_light {
            if self.light_gpu.take().is_some() {
                let _ = f.device.poll(wgpu::PollType::Poll);
            }
            self.light_gpu = Some(LightGpuResources::new(
                f.device, f.queue, key, f.size, f.format, f.ui,
            ));
        }
        let light_gpu = self.light_gpu.as_mut().unwrap();
        let gpu = self.gpu.as_mut().unwrap();

        // 1. Upload partitioned UI lists & encode any isolated layers.
        let clear = f.rt.clear_color();
        f.ui.set_fade_stops(f.rt.fade_stops());
        let ranges = f.ui.prepare_lists(
            f.device,
            f.queue,
            &mut f.rt.text.atlas,
            &[&self.base_ui, &self.text_ui, &self.over_ui],
            f.size,
        );
        f.ui.encode_layers(f.encoder);

        // 2. Pass A: draw non-glyph UI chrome (`base_raw`) and glyph chrome (`text_raw`) into
        //    8-bit sRGB-backed targets. When `srgb_blend == true`, Rune writes sRGB-encoded bytes
        //    through `unorm_view`; when `srgb_blend == false`, hardware encodes linear -> sRGB
        //    through `srgb_view`. In BOTH modes, `rune-light` reads `srgb_view` with free hardware
        //    sRGB -> linear decode (eliminating `base_lin`/`text_lin` and Pass B!).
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
            f.ui.draw_range(&mut pass, ui_render_format, ranges[0].clone());
        }
        {
            let mut pass = begin_pass(
                f.encoder,
                "light text_raw",
                text_render_view,
                Some([0.0; 4]),
            );
            f.ui.draw_range(&mut pass, ui_render_format, ranges[1].clone());
        }

        let base_view = &light_gpu.base_raw.srgb_view;
        let text_view = &light_gpu.text_raw.srgb_view;

        // 4. Pass C: render the live GPU-graded photograph in pure linear light into half-res `emission`
        //    ONLY when image/grade/camera/scissor actually changed (skips Pass C on UI hover/scroll
        //    and ~35 light-rig damping frames).
        let (ew, eh) = light_gpu.emit_size;
        let sx = ew as f32 / f.size.0.max(1) as f32;
        let sy = eh as f32 / f.size.1.max(1) as f32;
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
        let emit_key = {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut h = DefaultHasher::new();
            generation.hash(&mut h);
            ew.hash(&mut h);
            eh.hash(&mut h);
            emit_scissor.hash(&mut h);
            bytemuck::bytes_of(&emit_uniforms).hash(&mut h);
            let c = &f.rt.state.recipe.curves;
            for pts in [&c.rgb, &c.luma, &c.red, &c.green, &c.blue] {
                pts.len().hash(&mut h);
                for &[x, y] in pts {
                    x.to_bits().hash(&mut h);
                    y.to_bits().hash(&mut h);
                }
            }
            f.rt.state.recipe.layers.len().hash(&mut h);
            for layer in &f.rt.state.recipe.layers {
                layer.enabled.hash(&mut h);
                layer.opacity.to_bits().hash(&mut h);
                layer.inverted.hash(&mut h);
                layer.masks.len().hash(&mut h);
            }
            rune_editor_engine::hash_creative_state(&f.rt.state.recipe, &mut h);
            h.finish()
        };
        if light_gpu.last_emission_key != Some(emit_key) {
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
            f.target,
        );
        if !lit_ok {
            self.render_unlit(f, base_uniforms, false);
            return;
        }

        // 6. Pass E: composite the 100% untouched, color-accurate graded photograph directly into
        //    `f.target`. Scissor tightly to `photo_rect` (+1px studio hairline) when unrotated and
        //    without crop/loupe overlays so the surrounding canvas matte retains the real-time
        //    2D Radiance Cascades ambient halo!
        let mut final_uniforms = base_uniforms;
        final_uniforms.slot_rect = slot_inst.rect;
        final_uniforms.dims[0] = f.size.0 as f32;
        final_uniforms.dims[1] = f.size.1 as f32;
        final_uniforms.flags[3] = if srgb_blend { 1.0 } else { 0.0 };
        f.write_buffer(gpu.uniform_buffer(), 0, bytemuck::bytes_of(&final_uniforms));
        {
            let use_tight_scissor = f.rt.state.camera.rotation_deg.abs() <= 0.01
                && !f.rt.state.camera.crop_mode
                && !f.rt.state.camera.loupe_enabled;
            let draw_rect = if use_tight_scissor {
                let x0 = (photo_rect[0] - 1.5).max(slot_inst.rect[0]);
                let y0 = (photo_rect[1] - 1.5).max(slot_inst.rect[1]);
                let x1 = (photo_rect[0] + photo_rect[2] + 1.5)
                    .min(slot_inst.rect[0] + slot_inst.rect[2]);
                let y1 = (photo_rect[1] + photo_rect[3] + 1.5)
                    .min(slot_inst.rect[1] + slot_inst.rect[3]);
                [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
            } else {
                slot_inst.rect
            };
            let mut pass = begin_pass(f.encoder, "photo color-accurate", f.target, None);
            if let Some((x, y, w, h)) = clamp_scissor(draw_rect, f.size.0, f.size.1) {
                pass.set_scissor_rect(x, y, w, h);
                gpu.draw(f.device, f.format, &mut pass);
            }
        }

        // 7. Pass F: draw floating viewport HUDs and top-level overlays on top of the lit frame
        //    with full working `backdrop_blur` and isolated layer transitions.
        if !ranges[2].is_empty() {
            f.ui.draw_target_range_with(
                f.encoder,
                f.target,
                f.format,
                wgpu::LoadOp::Load,
                ranges[2].clone(),
                &mut |_, _| {},
            );
        }

        self.drew_own = true;
        self.animating = self.light_rig.animating();
    }

    fn animating(&self) -> bool {
        self.animating
    }

    fn draws_own(&self) -> bool {
        self.drew_own
    }

    fn release_gpu(&mut self) {
        self.gpu = None;
        self.light_gpu = None;
        self.device_key = None;
        self.last_seen_size = (0, 0);
        self.resize_settle_until = 0.0;
        self.drew_own = false;
        self.animating = false;
        self.light_rig.reset();
    }
}
