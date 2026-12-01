//! MCP end-to-end coverage for the 2026-11 Develop Tools parity wave: every new develop
//! parameter is discoverable via `darkrune_get_schema` and editable via `darkrune_edit_photo`
//! (`patch` + `set`) against a live GUI host bridge, with out-of-range input rejected.

use std::sync::{Arc, Mutex};

use darkrune_core::{CropAspect, CullFlag, DevelopRecipe};
use darkrune_decode::generate_demo_hdr_scene;
use serde_json::{Value, json};

use crate::{ActiveCanvasSnapshot, McpHostBridge, McpService, protocol};

struct LiveHost {
    snap: Mutex<ActiveCanvasSnapshot>,
}

impl McpHostBridge for LiveHost {
    fn active_canvas(&self) -> Option<ActiveCanvasSnapshot> {
        Some(self.snap.lock().unwrap().clone())
    }
    fn apply_live_recipe(
        &self,
        _target: Option<&std::path::Path>,
        new_recipe: DevelopRecipe,
        _summary: String,
    ) -> Result<bool, String> {
        self.snap.lock().unwrap().recipe = new_recipe;
        Ok(true)
    }
}

#[test]
fn mcp_develop_tools_wave_schema_patch_and_set_end_to_end() {
    let host = Arc::new(LiveHost {
        snap: Mutex::new(ActiveCanvasSnapshot {
            display_name: "devtools.dng".to_owned(),
            source_path: None,
            image: Arc::new(generate_demo_hdr_scene(120, 80)),
            is_working_proxy: false,
            native_dims: None,
            recipe: DevelopRecipe::default(),
            rating: 0,
            flag: CullFlag::None,
            color_tag: darkrune_core::ColorTag::None,
            demo_mode: true,
            folder: None,
            catalog_len: 1,
        }),
    });
    let svc = McpService::new(host.clone());
    let call = |id: u64, name: &str, arguments: Value| {
        svc.handle_request(&protocol::JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: Some(json!(id)),
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": name, "arguments": arguments })),
        })
        .unwrap()
    };

    let schema = call(1, "darkrune_get_schema", json!({}));
    let params = schema["result"]["structuredContent"]["schema"]["parameters"]
        .as_array()
        .expect("schema parameters");
    for id in [
        "nr_details",
        "nr_single_pixel",
        "moire_amount",
        "moire_pattern",
        "highlight_recovery",
        "lens.sharpness_falloff",
        "lens.diffraction",
        "lens.hide_distorted",
        "geometry.keystone_skew",
        "geometry.custom_ratio",
        "geometry.switch_orientation",
    ] {
        assert!(
            params.iter().any(|p| p["id"] == id),
            "darkrune_get_schema missing '{id}'"
        );
    }

    let resp = call(
        2,
        "darkrune_edit_photo",
        json!({
            "patch": {
                "nr_details": 0.4,
                "nr_single_pixel": 0.3,
                "moire_amount": 0.6,
                "moire_pattern": 0.25,
                "highlight_recovery": 0.9,
                "lens": { "distortion": 0.5, "hide_distorted": true, "diffraction": 0.2 },
                "geometry": { "keystone_skew": -0.3, "custom_ratio": [7.0, 5.0] }
            },
            "set": {
                "lens.sharpness_falloff": 0.45,
                "geometry.switch_orientation": true
            }
        }),
    );
    assert_eq!(resp["result"]["isError"], false, "edit failed: {resp}");
    let rec = host.snap.lock().unwrap().recipe.clone();
    assert!((rec.nr_details - 0.4).abs() < 1e-5);
    assert!((rec.nr_single_pixel - 0.3).abs() < 1e-5);
    assert!((rec.moire_amount - 0.6).abs() < 1e-5);
    assert!((rec.moire_pattern - 0.25).abs() < 1e-5);
    assert!((rec.highlight_recovery - 0.9).abs() < 1e-5);
    assert!(rec.lens.hide_distorted);
    assert!((rec.lens.diffraction - 0.2).abs() < 1e-5);
    assert!((rec.lens.sharpness_falloff - 0.45).abs() < 1e-5);
    assert!((rec.geometry.keystone_skew + 0.3).abs() < 1e-5);
    assert_eq!(rec.geometry.aspect_preset, CropAspect::Custom);
    assert_eq!(rec.geometry.custom_ratio, [5.0, 7.0], "switched 7:5 -> 5:7");

    // Untrusted input is bounds-checked.
    for bad in [
        json!({ "patch": { "nr_details": 1.5 } }),
        json!({ "patch": { "lens": { "diffraction": -0.2 } } }),
        json!({ "patch": { "geometry": { "custom_ratio": [1000.0, 1.0] } } }),
        json!({ "set": { "geometry.custom_ratio": "abc" } }),
        json!({ "patch": { "moire_bogus": 0.2 } }),
    ] {
        let r = call(3, "darkrune_edit_photo", bad.clone());
        assert_eq!(r["result"]["isError"], true, "should reject {bad}: {r}");
    }

    // Preview renders the full new stack without error.
    let prev = call(
        4,
        "darkrune_preview_photo",
        json!({ "max_edge": 256, "quality": 80 }),
    );
    assert_eq!(prev["result"]["isError"], false, "preview failed: {prev}");
}
