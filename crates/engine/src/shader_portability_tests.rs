//! Rune compiles WGSL at run time with one translator per platform, so a shader that works on
//! Metal can still fail elsewhere. These run on any machine, without a GPU.

use rune_wgsl::{SpvOptions, WgslCapabilities, parse_and_validate_with_caps, spv};

#[test]
fn every_shader_entry_point_compiles_for_vulkan() {
    let mut failures = Vec::new();
    for (file, source) in [
        ("develop.wgsl", crate::DEVELOP_WGSL),
        (
            "creative_spatial.wgsl",
            crate::creative_gpu::CREATIVE_SPATIAL_WGSL,
        ),
        (
            "creative_compose.wgsl",
            crate::creative_gpu::CREATIVE_COMPOSE_WGSL,
        ),
    ] {
        let module = parse_and_validate_with_caps(source, WgslCapabilities::all())
            .unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(!module.entry_points().is_empty(), "{file}");
        for entry in module.entry_points() {
            let opts = SpvOptions {
                entry_point: Some(entry.name.clone()),
                ..SpvOptions::default()
            };
            if let Err(e) = spv::emit_spv(&module, &opts) {
                failures.push(format!("{file} {}: {e}", entry.name));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
