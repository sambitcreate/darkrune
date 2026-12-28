//! GPU tests for the procedural effects: film grain (develop) and the analog grain, dust, light
//! leak, halftone and border creative layers.

use crate::parity_ext_tests::{
    creative_rect_hdr_image, render_rect_creative_parity, require_gpu_device,
};
use crate::*;
use darkrune_core::creative::{
    BorderStyle, CreativeLayer, CreativeLayerKind, HalftonePattern, LightLeakStyle,
};
use darkrune_core::{DevelopRecipe, GrainType};

fn grain_kind(size: f32, color_chroma: f32) -> CreativeLayerKind {
    CreativeLayerKind::AnalogGrain {
        amount: 0.8,
        size,
        roughness: 0.6,
        color_chroma,
        shadow_weight: 0.5,
        highlight_rolloff: 0.5,
    }
}

fn dust_kind(size: f32) -> CreativeLayerKind {
    CreativeLayerKind::DustAndScratches {
        dust_density: 0.9,
        hair_density: 0.9,
        scratch_density: 0.9,
        brightness: 1.0,
        size,
        contrast: 0.6,
    }
}

fn leak_kind(style: LightLeakStyle) -> CreativeLayerKind {
    CreativeLayerKind::LightLeak {
        style,
        amount: 0.8,
        position: [0.1, 0.3],
        angle_deg: 25.0,
        spread: 0.5,
        color_a: [1.0, 0.55, 0.2],
        color_b: [0.8, 0.1, 0.05],
    }
}

fn halftone_kind(pattern: HalftonePattern, frequency: f32, contrast: f32) -> CreativeLayerKind {
    CreativeLayerKind::Halftone {
        pattern,
        frequency,
        angle_deg: 33.0,
        contrast,
        dot_gain: 0.1,
        ink_color: [0.05, 0.04, 0.06],
        paper_color: [0.97, 0.95, 0.90],
        color_mix: 0.4,
    }
}

fn border_kind(style: BorderStyle) -> CreativeLayerKind {
    CreativeLayerKind::BorderFrame {
        style,
        width: 0.06,
        aspect_inner: 0.0,
        roughness: 0.8,
        corner_radius: 0.02,
        color: [0.06, 0.05, 0.05],
        inner_shadow: 0.5,
    }
}

fn layer_recipe(kind: CreativeLayerKind) -> DevelopRecipe {
    let mut layer = CreativeLayer::new("fx", "FX", kind);
    layer.seed = 77;
    DevelopRecipe {
        look_seed: 2026,
        creative_layers: vec![layer],
        ..DevelopRecipe::default()
    }
}

/// Every procedural effect in every style, with a label.
fn all_effects() -> Vec<(String, DevelopRecipe)> {
    let mut out = Vec::new();
    for grain_type in GrainType::ALL {
        for grain_size in [0.0, 1.0] {
            out.push((
                format!("film grain {grain_type:?} size {grain_size}"),
                DevelopRecipe {
                    grain: 0.8,
                    grain_type,
                    grain_size,
                    ..DevelopRecipe::default()
                },
            ));
        }
    }
    let mut add = |name: String, kind| out.push((name, layer_recipe(kind)));
    for size in [0.0, 0.5, 1.0] {
        add(format!("analog grain mono {size}"), grain_kind(size, 0.0));
        add(format!("analog grain colour {size}"), grain_kind(size, 0.7));
    }
    for size in [0.1, 0.7, 2.0] {
        add(format!("dust {size}"), dust_kind(size));
    }
    for s in LightLeakStyle::ALL {
        add(format!("light leak {s:?}"), leak_kind(s));
    }
    for p in HalftonePattern::ALL {
        for (frequency, contrast) in [(16.0, 1.0), (120.0, 0.7), (400.0, 0.0)] {
            add(
                format!("halftone {p:?} {frequency}"),
                halftone_kind(p, frequency, contrast),
            );
        }
    }
    for s in BorderStyle::ALL {
        add(format!("border {s:?}"), border_kind(s));
    }
    out
}

#[test]
fn every_effect_and_style_matches_the_export() {
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let mut failures = Vec::new();
    // Landscape and portrait frames.
    for (generation, w, h) in [(901, 1080, 720), (902, 640, 960)] {
        let img = creative_rect_hdr_image(w, h);
        gpu.ensure_image_uploaded(&device, &queue, generation, &img);
        for (name, recipe) in all_effects() {
            let (max_diff, worst, _) =
                render_rect_creative_parity(&device, &queue, &mut gpu, &img, &recipe);
            if max_diff >= 2e-3 {
                failures.push(format!("{name} at {w}x{h}: {max_diff:.5} at {worst}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "GPU/CPU drift:\n{}",
        failures.join("\n")
    );
}

/// The viewer at fit size and an export of the same pixel size must show the same picture: same
/// grain strength, same dots, same specks. A flat photo leaves nothing but the effect.
#[test]
fn fit_view_matches_an_export_of_the_same_size() {
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let mut img = creative_rect_hdr_image(1800, 1200);
    for px in img.rgba16f.as_chunks_mut::<4>().0 {
        *px = [half::f16::from_f32(0.18); 4];
    }
    gpu.ensure_image_uploaded(&device, &queue, 903, &img);
    let mut failures = Vec::new();
    for (w, h) in [(1200u32, 800u32), (450, 300)] {
        for (name, recipe) in all_effects() {
            let (tw, th) = (w + 56, h + 56);
            let camera = ViewportCamera::default();
            let view = crate::tests::render_offscreen_rgba32f(
                &device, &queue, &mut gpu, &camera, &recipe, tw, th,
            );
            let options = darkrune_decode::ExportOptions {
                max_edge: Some(w),
                ..Default::default()
            };
            let (cw, ch, export) =
                darkrune_decode::export::render_developed_srgb_f32(&img, &recipe, &options)
                    .expect("export");
            assert_eq!((cw, ch), (w, h));
            // Dithering is per pixel of the full-size frame, so light leaks may differ by it.
            let limit = if name.starts_with("light leak") {
                9e-3
            } else {
                2e-3
            };
            let mut max_diff = 0.0f32;
            for y in 0..h {
                for x in 0..w {
                    let gp = view[((y + 28) * tw + x + 28) as usize];
                    let cp = export[(y * w + x) as usize];
                    for c in 0..3 {
                        let d = (darkrune_core::linear_to_srgb(gp[c]) - cp[c]).abs();
                        max_diff = max_diff.max(d);
                    }
                }
            }
            if max_diff >= limit {
                failures.push(format!("{name} at {w}x{h}: {max_diff:.5}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "viewer and export differ:\n{}",
        failures.join("\n")
    );
}

/// Prints the GPU cost of drawing one full viewer frame with each procedural effect, in
/// milliseconds above the same frame without it. Run with
/// `cargo test --release -p darkrune-engine procedural_gpu_cost -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark"]
fn procedural_gpu_cost() {
    const W: u32 = 2880;
    const H: u32 = 1800;
    const FRAMES: u32 = 6;
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_rect_hdr_image(1500, 1000);
    gpu.ensure_image_uploaded(&device, &queue, 900, &img);
    let target = device
        .create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default());

    let mut time = |recipe: &DevelopRecipe| -> f64 {
        gpu.ensure_curve_lut_uploaded(&queue, recipe);
        gpu.ensure_layer_masks_uploaded(&queue, recipe);
        let uniforms = DevelopUniforms::build(
            [0.0, 0.0, W as f32, H as f32],
            [W, H],
            gpu.image_size(),
            &ViewportCamera::default(),
            recipe,
            false,
        );
        queue.write_buffer(gpu.uniform_buffer(), 0, bytemuck::bytes_of(&uniforms));
        let mut best = f64::MAX;
        for _ in 0..6 {
            let mut encoder = device.create_command_encoder(&Default::default());
            let generation = gpu.uploaded_generation;
            gpu.prepare_creative_passes(
                &device,
                &queue,
                &mut encoder,
                generation,
                recipe,
                &uniforms,
                None,
            );
            for _ in 0..FRAMES {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                    multiview_mask: None,
                });
                gpu.draw(&device, wgpu::TextureFormat::Rgba16Float, &mut pass);
            }
            let start = std::time::Instant::now();
            queue.submit(Some(encoder.finish()));
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            best = best.min(start.elapsed().as_secs_f64() * 1e3 / f64::from(FRAMES));
        }
        best
    };

    let mut cases = vec![(
        "develop pass, no grain".to_owned(),
        true,
        DevelopRecipe::default(),
    )];
    for grain_type in GrainType::ALL {
        cases.push((
            format!("  film grain {grain_type:?}"),
            false,
            DevelopRecipe {
                grain: 0.5,
                grain_type,
                ..DevelopRecipe::default()
            },
        ));
    }
    let headroom = CreativeLayerKind::TonalHeadroom {
        shadow_lift: 0.0,
        shadow_range_lo: 0.0,
        shadow_range_hi: 0.3,
        highlight_pull: 0.0,
        highlight_range_lo: 0.7,
        highlight_range_hi: 1.0,
    };
    cases.push((
        "compose pass, empty layer".to_owned(),
        true,
        layer_recipe(headroom),
    ));
    let mut add = |name: String, kind| cases.push((name, false, layer_recipe(kind)));
    add("  analog grain mono".to_owned(), grain_kind(0.5, 0.0));
    add("  analog grain colour".to_owned(), grain_kind(0.5, 0.5));
    add("  dust and scratches".to_owned(), dust_kind(0.5));
    for s in LightLeakStyle::ALL {
        add(format!("  light leak {s:?}"), leak_kind(s));
    }
    for p in HalftonePattern::ALL {
        add(format!("  halftone {p:?}"), halftone_kind(p, 120.0, 0.7));
    }
    for s in BorderStyle::ALL {
        add(format!("  border {s:?}"), border_kind(s));
    }

    // Interleaved rounds, keeping the minimum, so load from other processes cancels out.
    let mut best = vec![f64::MAX; cases.len()];
    for _ in 0..12 {
        for (slot, (_, _, recipe)) in best.iter_mut().zip(&cases) {
            *slot = slot.min(time(recipe));
        }
    }
    let mut base = 0.0;
    for (ms, (name, is_base, _)) in best.iter().zip(&cases) {
        if *is_base {
            base = *ms;
            println!("{name}: {ms:.3} ms/frame");
        } else {
            println!("{name}: +{:.3} ms", ms - base);
        }
    }
}
