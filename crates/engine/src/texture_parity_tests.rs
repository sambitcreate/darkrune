//! GPU ↔ CPU parity and upload behaviour of mipmapped, hex-tiled texture passes.

use crate::parity_ext_tests::{
    creative_rect_hdr_image, render_rect_creative_parity, require_gpu_device,
};
use crate::tests::render_offscreen_rgba32f;
use crate::*;
use darkrune_core::creative::{BlendMode, CreativeLayer, CreativeLayerKind, TextureStackMode};
use darkrune_core::{BUILTIN_TEXTURE_SPECS, DevelopRecipe, PROCEDURAL_TEXTURE_SPECS};
use darkrune_decode::LinearImage;

fn texture_recipe(id: &str, mode: TextureStackMode, scale: f32, blend: BlendMode) -> DevelopRecipe {
    let mut layer = CreativeLayer::new(
        "tex",
        "Texture",
        CreativeLayerKind::TextureStack {
            texture_id: id.to_owned(),
            secondary_texture_id: None,
            mode,
            pass_count: 3,
            scale,
            contrast: 0.1,
            randomize_passes: true,
            tint: [1.0, 0.95, 0.86],
            tint_strength: 0.3,
        },
    );
    layer.blend_mode = blend;
    layer.fill_opacity = 0.7;
    layer.seed = 11;
    DevelopRecipe {
        look_seed: 4096,
        creative_layers: vec![layer],
        ..DevelopRecipe::default()
    }
}

fn flat_image(w: u32, h: u32) -> LinearImage {
    let mut img = creative_rect_hdr_image(w, h);
    for px in img.rgba16f.as_chunks_mut::<4>().0 {
        px[..3].fill(half::f16::from_f32(0.18));
    }
    img
}

#[test]
fn gpu_cpu_parity_every_texture_stack_mode_blend_and_mip_level() {
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_rect_hdr_image(420, 300);
    gpu.ensure_image_uploaded(&device, &queue, 501, &img);

    let modes = [
        TextureStackMode::Single,
        TextureStackMode::SoftWeave,
        TextureStackMode::PaperBurn,
        TextureStackMode::ScreenDiff,
    ];
    // Spans magnification through several mip levels, including fractional ones.
    let scales = [0.25, 0.7, 1.0, 2.3, 8.0];
    let ids = BUILTIN_TEXTURE_SPECS
        .iter()
        .chain(PROCEDURAL_TEXTURE_SPECS)
        .map(|s| s.id);
    let by_texture = ids.enumerate().map(|(i, id)| {
        let (mode, scale) = (modes[i % 4].clone(), scales[i % 5]);
        texture_recipe(id, mode, scale, BlendMode::Normal)
    });
    let by_blend = BlendMode::ALL
        .into_iter()
        .map(|blend| texture_recipe("paper_cotton_rag", TextureStackMode::Single, 1.0, blend));
    let mut worst = 0.0_f32;
    for recipe in by_texture.chain(by_blend) {
        let (diff, at, _) = render_rect_creative_parity(&device, &queue, &mut gpu, &img, &recipe);
        worst = worst.max(diff);
        assert!(
            diff < 2e-3,
            "texture parity drift {diff:.5} at {at}: {:?}",
            recipe.creative_layers[0]
        );
    }
    eprintln!("texture parity worst diff: {worst:.2e}");
}

#[test]
fn fit_view_filters_textures_like_an_export_of_the_same_size() {
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = flat_image(1200, 800);
    gpu.ensure_image_uploaded(&device, &queue, 502, &img);
    let recipe = texture_recipe(
        "grain_high_iso",
        TextureStackMode::Single,
        1.0,
        BlendMode::Normal,
    );
    let (w, h) = (300u32, 200u32);
    let (tw, th) = (w + 56, h + 56);
    let cam = ViewportCamera::default();
    let shown = render_offscreen_rgba32f(&device, &queue, &mut gpu, &cam, &recipe, tw, th);
    let (_, _, exported) = darkrune_decode::export::render_developed_srgb_f32(
        &flat_image(w, h),
        &recipe,
        &darkrune_decode::ExportOptions::default(),
    )
    .expect("render cpu export");
    let worst = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let g = shown[((28 + y) * tw + 28 + x) as usize][1];
            (darkrune_core::linear_to_srgb(g) - exported[i as usize][1]).abs()
        })
        .fold(0.0_f32, f32::max);
    assert!(
        worst < 2e-3,
        "fit view differs from a same-size export: {worst:.4}"
    );
}

#[test]
fn only_textures_in_use_are_uploaded() {
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = flat_image(64, 64);
    gpu.ensure_image_uploaded(&device, &queue, 503, &img);
    let cam = ViewportCamera::default();
    let render = |gpu: &mut DevelopGpuResources, recipe: &DevelopRecipe| {
        render_offscreen_rgba32f(&device, &queue, gpu, &cam, recipe, 120, 120);
    };

    let grain_only = DevelopRecipe {
        creative_layers: vec![CreativeLayer::new(
            "grain",
            "Grain",
            CreativeLayerKind::AnalogGrain {
                amount: 0.3,
                size: 0.5,
                roughness: 0.5,
                color_chroma: 0.2,
                shadow_weight: 0.5,
                highlight_rolloff: 0.5,
            },
        )],
        ..DevelopRecipe::default()
    };
    render(&mut gpu, &grain_only);
    assert!(
        gpu.resident_textures().is_empty(),
        "no texture layer, no tile"
    );

    let single = |id: &str| texture_recipe(id, TextureStackMode::Single, 1.0, BlendMode::Normal);
    render(&mut gpu, &single("paper_cotton_rag"));
    assert_eq!(gpu.resident_textures(), ["paper_cotton_rag"]);
    render(&mut gpu, &single("grit_scratched_print"));
    assert_eq!(gpu.resident_textures(), ["grit_scratched_print"]);

    let mut both = single("paper_cotton_rag");
    both.creative_layers
        .extend(single("grit_scratched_print").creative_layers);
    render(&mut gpu, &both);
    assert_eq!(gpu.resident_textures().len(), 2);

    render(&mut gpu, &DevelopRecipe::default());
    assert!(gpu.resident_textures().is_empty(), "idle releases tiles");
}
