//! Hermetic end-to-end MCP tests for Creative Knowledge Base, Creative Layer Stack,
//! Repeatable Looks (`.drlook.json`), MCP resources, live GUI bridge sync, and security invariants.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use darkrune_core::{
    CropAspect, CullFlag, DevelopRecipe, EditActor, MAX_CREATIVE_LAYERS, MAX_LOOK_BYTES, PhotoMeta,
};
use darkrune_decode::generate_demo_hdr_scene;
use serde_json::{Value, json};

use crate::{ActiveCanvasSnapshot, McpHostBridge, McpService, protocol};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "darkrune-mcp-creative-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct MockLiveHost {
    snap: Mutex<ActiveCanvasSnapshot>,
    allow_live: bool,
    summaries: Mutex<Vec<String>>,
}

impl McpHostBridge for MockLiveHost {
    fn active_canvas(&self) -> Option<ActiveCanvasSnapshot> {
        Some(self.snap.lock().unwrap().clone())
    }

    fn allows_live_edits(&self) -> bool {
        self.allow_live
    }

    fn apply_live_recipe(
        &self,
        _target: Option<&std::path::Path>,
        new_recipe: DevelopRecipe,
        summary: String,
    ) -> Result<bool, String> {
        if !self.allow_live {
            return Err("Live edits disabled".to_owned());
        }
        self.snap.lock().unwrap().recipe = new_recipe;
        self.summaries.lock().unwrap().push(summary);
        Ok(true)
    }
}

fn call_rpc(svc: &McpService, id: u64, method: &str, params: Value) -> Value {
    svc.handle_request(&protocol::JsonRpcRequest {
        jsonrpc: "2.0".to_owned(),
        id: Some(json!(id)),
        method: method.to_owned(),
        params: Some(params),
    })
    .expect("rpc response")
}

fn call_tool(svc: &McpService, id: u64, name: &str, arguments: Value) -> Value {
    call_rpc(
        svc,
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
}

#[test]
fn mcp_creative_resources_and_kb_tools() {
    let tmp = unique_temp_dir("kb");
    let looks_dir = tmp.join("looks");
    let textures_dir = tmp.join("textures");

    let host = Arc::new(MockLiveHost {
        snap: Mutex::new(ActiveCanvasSnapshot {
            display_name: "night_scene.dng".to_owned(),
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
        allow_live: true,
        summaries: Mutex::new(Vec::new()),
    });
    let svc = McpService::new(host)
        .with_looks_dir(looks_dir)
        .with_textures_dir(textures_dir);

    // 1. resources/list includes all 4 creative resources (incl. darkrune://creative/schema)
    let res_list = call_rpc(&svc, 1, "resources/list", json!({}));
    let uris: Vec<&str> = res_list["result"]["resources"]
        .as_array()
        .expect("resources array")
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    for uri in [
        "darkrune://creative/knowledge",
        "darkrune://creative/textures",
        "darkrune://creative/looks",
        "darkrune://creative/schema",
    ] {
        assert!(uris.contains(&uri), "missing resource {uri}: {uris:?}");
        let read = call_rpc(&svc, 2, "resources/read", json!({ "uri": uri }));
        let text = read["result"]["contents"][0]["text"]
            .as_str()
            .expect("resource text");
        let parsed: Value = serde_json::from_str(text).expect("valid resource JSON");
        assert!(parsed.is_object(), "resource {uri} should be JSON object");
        if uri == "darkrune://creative/schema" {
            assert_eq!(parsed["kinds"].as_array().unwrap().len(), 14);
            assert_eq!(parsed["blend_modes"].as_array().unwrap().len(), 17);
        }
    }

    // 2. tools/list includes all 3 new creative tools
    let tools = call_rpc(&svc, 3, "tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for name in [
        "darkrune_creative_kb",
        "darkrune_creative_stack",
        "darkrune_looks",
    ] {
        assert!(names.contains(&name), "missing tool {name}");
    }

    // 3. darkrune_creative_kb actions
    let search = call_tool(
        &svc,
        4,
        "darkrune_creative_kb",
        json!({ "action": "search", "query": "special-8", "category": "rule" }),
    );
    assert_eq!(search["result"]["isError"], false, "{search}");
    assert!(
        search["result"]["structuredContent"]["total_hits"]
            .as_u64()
            .unwrap()
            >= 1
    );

    let stocks = call_tool(
        &svc,
        5,
        "darkrune_creative_kb",
        json!({ "action": "list_stocks" }),
    );
    assert_eq!(stocks["result"]["structuredContent"]["count"], 20);

    let papers = call_tool(
        &svc,
        6,
        "darkrune_creative_kb",
        json!({ "action": "list_papers" }),
    );
    assert_eq!(papers["result"]["structuredContent"]["count"], 12);

    let procs = call_tool(
        &svc,
        7,
        "darkrune_creative_kb",
        json!({ "action": "list_processes" }),
    );
    assert_eq!(procs["result"]["structuredContent"]["count"], 12);

    let rules = call_tool(
        &svc,
        8,
        "darkrune_creative_kb",
        json!({ "action": "list_rules" }),
    );
    assert_eq!(rules["result"]["structuredContent"]["count"], 15);

    let textures = call_tool(
        &svc,
        9,
        "darkrune_creative_kb",
        json!({ "action": "list_textures", "category": "paper" }),
    );
    assert_eq!(textures["result"]["structuredContent"]["count"], 4);

    let entry = call_tool(
        &svc,
        10,
        "darkrune_creative_kb",
        json!({ "action": "get_entry", "id": "portra_400" }),
    );
    assert_eq!(entry["result"]["isError"], false);
    assert_eq!(
        entry["result"]["structuredContent"]["category"],
        "film_stock"
    );

    let suggest = call_tool(
        &svc,
        11,
        "darkrune_creative_kb",
        json!({ "action": "suggest_for_photo" }),
    );
    assert_eq!(suggest["result"]["isError"], false, "{suggest}");
    assert_eq!(
        suggest["result"]["structuredContent"]["active_gui_canvas"],
        true
    );
    let suggestions = suggest["result"]["structuredContent"]["suggestions"]
        .as_array()
        .unwrap();
    assert!(!suggestions.is_empty());
    assert!(
        suggestions[0]["suggested_look_id"].is_string(),
        "actionable suggest_for_photo must expose suggested_look_id: {}",
        suggestions[0]
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_creative_stack_live_sync_sidecar_revision_and_bounds() {
    let tmp = unique_temp_dir("stack");
    let photo_path = tmp.join("frame.png");
    std::fs::write(&photo_path, b"placeholder").expect("write photo stub");

    // Pre-seed sidecar with revision 4 and history so we verify revision & history are preserved!
    let mut seed_meta = PhotoMeta {
        revision: 4,
        ..PhotoMeta::default()
    };
    seed_meta.push_history(
        EditActor::Human,
        "Initial human grade".to_owned(),
        Vec::new(),
        None,
    );
    seed_meta
        .save_sidecar_in_place(&photo_path)
        .expect("seed sidecar");
    let expected_prev_rev = seed_meta.revision;

    let host = Arc::new(MockLiveHost {
        snap: Mutex::new(ActiveCanvasSnapshot {
            display_name: "frame.png".to_owned(),
            source_path: Some(photo_path.clone()),
            image: Arc::new(generate_demo_hdr_scene(96, 64)),
            is_working_proxy: false,
            native_dims: None,
            recipe: seed_meta.recipe.clone(),
            rating: 0,
            flag: CullFlag::None,
            color_tag: darkrune_core::ColorTag::None,
            demo_mode: false,
            folder: Some(tmp.clone()),
            catalog_len: 1,
        }),
        allow_live: true,
        summaries: Mutex::new(Vec::new()),
    });
    let svc = McpService::new(host.clone())
        .with_looks_dir(tmp.join("looks"))
        .with_textures_dir(tmp.join("textures"));

    // Add a Halation layer + TextureStack layer
    let add1 = call_tool(
        &svc,
        1,
        "darkrune_creative_stack",
        json!({
            "action": "add",
            "id": "hal_1",
            "name": "Red Halation",
            "kind": { "type": "halation", "amount": 0.75, "threshold": 1.05 }
        }),
    );
    assert_eq!(add1["result"]["isError"], false, "{add1}");
    assert_eq!(
        add1["result"]["structuredContent"]["live_gui_updated"],
        true
    );
    assert_eq!(
        add1["result"]["structuredContent"]["revision"].as_u64(),
        Some(expected_prev_rev + 1)
    );

    // Verify sidecar preserved prior history and incremented monotonically
    let loaded = PhotoMeta::load_sidecar(&photo_path).unwrap().unwrap();
    assert_eq!(loaded.revision, expected_prev_rev + 1);
    assert_eq!(loaded.history.len(), 2);
    assert_eq!(loaded.history[0].summary, "Initial human grade");

    let add2 = call_tool(
        &svc,
        2,
        "darkrune_creative_stack",
        json!({
            "action": "add",
            "id": "tex_1",
            "name": "Cotton Burn",
            "blend_mode": "color_burn",
            "opacity": 0.85,
            "fill_opacity": 0.35,
            "blend_if_underlying": { "black_lo": 0.0, "black_hi": 0.25, "white_lo": 0.85, "white_hi": 1.0 },
            "kind": { "type": "texture_stack", "texture_id": "paper_cotton_rag", "mode": { "mode": "paper_burn" } }
        }),
    );
    assert_eq!(add2["result"]["isError"], false, "{add2}");

    // Update, reorder, toggle, set_mask, reroll_seed
    let upd = call_tool(
        &svc,
        3,
        "darkrune_creative_stack",
        json!({ "action": "update", "id": "tex_1", "fill_opacity": 0.42 }),
    );
    assert_eq!(upd["result"]["isError"], false, "{upd}");

    let reord = call_tool(
        &svc,
        4,
        "darkrune_creative_stack",
        json!({ "action": "reorder", "from": 1, "to": 0 }),
    );
    assert_eq!(reord["result"]["isError"], false, "{reord}");
    assert_eq!(
        host.snap.lock().unwrap().recipe.creative_layers[0].id,
        "tex_1"
    );

    let tog = call_tool(
        &svc,
        5,
        "darkrune_creative_stack",
        json!({ "action": "toggle", "index": 0 }),
    );
    assert_eq!(tog["result"]["isError"], false, "{tog}");
    assert!(!host.snap.lock().unwrap().recipe.creative_layers[0].enabled);

    let mask = call_tool(
        &svc,
        6,
        "darkrune_creative_stack",
        json!({ "action": "set_mask", "index": 0, "mask_kind": "radial", "mask_op": "subtract", "mask_inverted": true }),
    );
    assert_eq!(mask["result"]["isError"], false, "{mask}");
    assert_eq!(
        host.snap.lock().unwrap().recipe.creative_layers[0]
            .masks
            .len(),
        1
    );

    let reroll = call_tool(
        &svc,
        7,
        "darkrune_creative_stack",
        json!({ "action": "reroll_seed", "seed": 7777 }),
    );
    assert_eq!(reroll["result"]["isError"], false, "{reroll}");
    assert_eq!(host.snap.lock().unwrap().recipe.look_seed, 7777);

    // Security & validation checks: invalid texture, invalid blend_mode, unknown key, > MAX_CREATIVE_LAYERS
    for bad in [
        json!({ "action": "add", "kind": { "type": "texture_stack", "texture_id": "../../etc/passwd" } }),
        json!({ "action": "add", "blend_mode": "bogus_mode", "kind": "halation" }),
        json!({ "action": "add", "kind": { "type": "halation", "bogus_field": 1.0 } }),
        json!({ "action": "add", "opacity": 2.5, "kind": "halation" }),
        json!({ "action": "list", "untrusted_dir": "/tmp" }),
    ] {
        let r = call_tool(&svc, 8, "darkrune_creative_stack", bad.clone());
        assert_eq!(r["result"]["isError"], true, "should reject {bad}: {r}");
    }

    // Fill up to MAX_CREATIVE_LAYERS (currently 2 -> add 10 more -> 12), then 13th MUST fail!
    for i in 0..(MAX_CREATIVE_LAYERS - 2) {
        let r = call_tool(
            &svc,
            100 + i as u64,
            "darkrune_creative_stack",
            json!({ "action": "add", "kind": "analog_grain" }),
        );
        assert_eq!(r["result"]["isError"], false, "layer {i}: {r}");
    }
    let overflow = call_tool(
        &svc,
        200,
        "darkrune_creative_stack",
        json!({ "action": "add", "kind": "analog_grain" }),
    );
    assert_eq!(overflow["result"]["isError"], true, "13th layer must fail");

    let clear = call_tool(
        &svc,
        201,
        "darkrune_creative_stack",
        json!({ "action": "clear" }),
    );
    assert_eq!(clear["result"]["isError"], false);
    assert!(host.snap.lock().unwrap().recipe.creative_layers.is_empty());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_looks_workflow_edit_photo_look_and_security_guards() {
    let tmp = unique_temp_dir("looks");
    let looks_dir = tmp.join("looks");
    let export_dir = tmp.join("exports");
    std::fs::create_dir_all(&export_dir).unwrap();

    let mut initial = DevelopRecipe::default();
    initial.geometry.aspect_preset = CropAspect::FourFive;
    initial.geometry.straighten_deg = 2.5;

    let host = Arc::new(MockLiveHost {
        snap: Mutex::new(ActiveCanvasSnapshot {
            display_name: "portrait.dng".to_owned(),
            source_path: None,
            image: Arc::new(generate_demo_hdr_scene(96, 64)),
            is_working_proxy: false,
            native_dims: None,
            recipe: initial.clone(),
            rating: 0,
            flag: CullFlag::None,
            color_tag: darkrune_core::ColorTag::None,
            demo_mode: true,
            folder: None,
            catalog_len: 1,
        }),
        allow_live: true,
        summaries: Mutex::new(Vec::new()),
    });
    let svc = McpService::new(host.clone())
        .with_looks_dir(looks_dir.clone())
        .with_textures_dir(tmp.join("textures"));

    // 1. Apply built-in Look via darkrune_looks and confirm crop/geometry preserved!
    let applied = call_tool(
        &svc,
        1,
        "darkrune_looks",
        json!({ "action": "apply", "id": "portra_400_cotton", "intensity": 0.9, "seed": 4242 }),
    );
    assert_eq!(applied["result"]["isError"], false, "{applied}");
    let rec = host.snap.lock().unwrap().recipe.clone();
    assert_eq!(rec.geometry.aspect_preset, CropAspect::FourFive);
    assert!((rec.geometry.straighten_deg - 2.5).abs() < 1e-5);
    assert_eq!(rec.look_seed, 4242);
    assert!(!rec.creative_layers.is_empty());

    // 2. Save custom Look, test overwrite: false rejection, then overwrite: true
    let saved = call_tool(
        &svc,
        2,
        "darkrune_looks",
        json!({
            "action": "save",
            "name": "My Studio Print",
            "description": "Custom editorial print",
            "tags": ["editorial"],
            "mood": ["warm"],
            "seed_policy": "per_photo"
        }),
    );
    assert_eq!(saved["result"]["isError"], false, "{saved}");
    assert_eq!(
        saved["result"]["structuredContent"]["id"],
        "my_studio_print"
    );

    let dup_save = call_tool(
        &svc,
        3,
        "darkrune_looks",
        json!({ "action": "save", "name": "My Studio Print" }),
    );
    assert_eq!(
        dup_save["result"]["isError"], true,
        "overwrite:false must reject duplicate save"
    );

    let overwrite_save = call_tool(
        &svc,
        4,
        "darkrune_looks",
        json!({ "action": "save", "name": "My Studio Print", "overwrite": true }),
    );
    assert_eq!(
        overwrite_save["result"]["isError"], false,
        "{overwrite_save}"
    );

    // 3. Export & Import with strict .drlook.json extension + overwrite: false + 1 MiB cap
    let bad_ext = export_dir.join("bad.json");
    let r_bad_ext = call_tool(
        &svc,
        5,
        "darkrune_looks",
        json!({ "action": "export_look", "id": "my_studio_print", "out": bad_ext }),
    );
    assert_eq!(
        r_bad_ext["result"]["isError"], true,
        "non-.drlook.json export must fail"
    );

    let raw_ext = export_dir.join("evil.ARW");
    let r_raw_ext = call_tool(
        &svc,
        6,
        "darkrune_looks",
        json!({ "action": "export_look", "id": "my_studio_print", "out": raw_ext }),
    );
    assert_eq!(
        r_raw_ext["result"]["isError"], true,
        "RAW extension export must fail"
    );

    let good_out = export_dir.join("studio.drlook.json");
    let r_export = call_tool(
        &svc,
        7,
        "darkrune_looks",
        json!({ "action": "export_look", "id": "my_studio_print", "out": good_out }),
    );
    assert_eq!(r_export["result"]["isError"], false, "{r_export}");
    assert!(good_out.is_file());

    // Second export without overwrite must fail
    let r_export_dup = call_tool(
        &svc,
        8,
        "darkrune_looks",
        json!({ "action": "export_look", "id": "my_studio_print", "out": good_out }),
    );
    assert_eq!(
        r_export_dup["result"]["isError"], true,
        "overwrite:false must protect export"
    );

    // Import under a new name
    let r_import = call_tool(
        &svc,
        9,
        "darkrune_looks",
        json!({ "action": "import_look", "file": good_out, "name": "Imported Studio" }),
    );
    assert_eq!(r_import["result"]["isError"], false, "{r_import}");
    assert_eq!(
        r_import["result"]["structuredContent"]["id"],
        "imported_studio"
    );

    // Oversized (> 1 MiB) .drlook.json import must be rejected
    let huge_file = export_dir.join("huge.drlook.json");
    std::fs::write(&huge_file, vec![b' '; MAX_LOOK_BYTES + 16]).unwrap();
    let r_huge = call_tool(
        &svc,
        10,
        "darkrune_looks",
        json!({ "action": "import_look", "file": huge_file }),
    );
    assert_eq!(
        r_huge["result"]["isError"], true,
        "oversized look must fail"
    );

    // 4. Traversal & untrusted base-dir rejection
    for bad in [
        json!({ "action": "show", "id": "../../etc/passwd" }),
        json!({ "action": "save", "name": "../escape" }),
        json!({ "action": "delete", "id": "../escape" }),
        json!({ "action": "delete", "id": "portra_400_cotton" }),
        json!({ "action": "list", "looks_dir": "/tmp" }),
    ] {
        let r = call_tool(&svc, 11, "darkrune_looks", bad.clone());
        assert_eq!(r["result"]["isError"], true, "must reject {bad}: {r}");
    }

    // 5. Remix & Randomize
    let remix = call_tool(
        &svc,
        12,
        "darkrune_looks",
        json!({
            "action": "remix",
            "look_a": "portra_400_cotton",
            "look_b": "cinestill_800t_halation",
            "weight": 0.4,
            "save_as": "Golden Neon"
        }),
    );
    assert_eq!(remix["result"]["isError"], false, "{remix}");

    let rand = call_tool(
        &svc,
        13,
        "darkrune_looks",
        json!({ "action": "randomize", "scope": "subtle", "seed": 9001 }),
    );
    assert_eq!(rand["result"]["isError"], false, "{rand}");

    // 6. darkrune_edit_photo with optional `look` alongside `patch`
    let edit_with_look = call_tool(
        &svc,
        14,
        "darkrune_edit_photo",
        json!({
            "look": { "id": "ilford_hp5_baryta", "intensity": 0.85, "seed": 555 },
            "patch": { "exposure": "+0.25", "look_seed": 556 }
        }),
    );
    assert_eq!(
        edit_with_look["result"]["isError"], false,
        "{edit_with_look}"
    );
    let rec2 = host.snap.lock().unwrap().recipe.clone();
    assert_eq!(rec2.look_seed, 556);
    assert!(rec2.bw.enabled);

    // 7. Delete saved user look
    let del = call_tool(
        &svc,
        15,
        "darkrune_looks",
        json!({ "action": "delete", "id": "imported_studio" }),
    );
    assert_eq!(del["result"]["isError"], false, "{del}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_p1_p2_macro_canonical_seed_blend_if_null_strict_keys_and_user_deps() {
    let tmp = unique_temp_dir("p1p2");
    let dir_a = tmp.join("a");
    let dir_b = tmp.join("b");
    let looks_dir = tmp.join("looks");
    let textures_dir = tmp.join("textures");
    let export_dir = tmp.join("exports");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    std::fs::create_dir_all(&export_dir).unwrap();

    // Create two photos with the exact same filename in different folders
    let photo_a = dir_a.join("DSC_0100.png");
    let photo_b = dir_b.join("DSC_0100.png");
    let mut png = Vec::new();
    let img_buf = image::RgbImage::from_pixel(4, 4, image::Rgb([120, 120, 120]));
    img_buf
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&photo_a, &png).unwrap();
    std::fs::write(&photo_b, &png).unwrap();

    // Pre-seed sidecar on photo_a with revision 3 + history
    let mut seed_meta = PhotoMeta {
        revision: 3,
        ..PhotoMeta::default()
    };
    seed_meta.push_history(
        EditActor::Human,
        "Human baseline".to_owned(),
        Vec::new(),
        None,
    );
    seed_meta.save_sidecar_in_place(&photo_a).unwrap();
    let prev_rev = seed_meta.revision;

    let host = Arc::new(MockLiveHost {
        snap: Mutex::new(ActiveCanvasSnapshot {
            display_name: "DSC_0100.png".to_owned(),
            source_path: Some(photo_a.clone()),
            image: Arc::new(generate_demo_hdr_scene(96, 64)),
            is_working_proxy: false,
            native_dims: None,
            recipe: seed_meta.recipe.clone(),
            rating: 0,
            flag: CullFlag::None,
            color_tag: darkrune_core::ColorTag::None,
            demo_mode: false,
            folder: Some(dir_a.clone()),
            catalog_len: 1,
        }),
        allow_live: true,
        summaries: Mutex::new(Vec::new()),
    });
    let svc = McpService::new(host.clone())
        .with_looks_dir(looks_dir.clone())
        .with_textures_dir(textures_dir.clone());

    // 1. Canonical per-photo seed matches across live GUI canvas (omitted path) and different folder!
    let live_apply = call_tool(
        &svc,
        1,
        "darkrune_looks",
        json!({
            "action": "apply",
            "id": "portra_400_cotton",
            "per_photo_seed": true,
            "salt": "90071992547409931"
        }),
    );
    assert_eq!(live_apply["result"]["isError"], false, "{live_apply}");
    let live_seed_str = live_apply["result"]["structuredContent"]["seed_str"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        live_apply["result"]["structuredContent"]["photo_seed_key"],
        "dsc_0100.png"
    );

    let disk_apply = call_tool(
        &svc,
        2,
        "darkrune_looks",
        json!({
            "action": "apply",
            "id": "portra_400_cotton",
            "path": photo_b,
            "per_photo_seed": true,
            "salt": "90071992547409931"
        }),
    );
    assert_eq!(disk_apply["result"]["isError"], false, "{disk_apply}");
    assert_eq!(
        disk_apply["result"]["structuredContent"]["seed_str"]
            .as_str()
            .unwrap(),
        live_seed_str,
        "live GUI canvas and photo in another folder with same filename must produce identical seed"
    );

    // 2. darkrune_looks { action: "macro" } syncs live GUI, pushes undo summary, preserves sidecar rev/history
    let macro_grain = call_tool(
        &svc,
        3,
        "darkrune_looks",
        json!({ "action": "macro", "target": "grain", "value": 1.5 }),
    );
    assert_eq!(macro_grain["result"]["isError"], false, "{macro_grain}");
    assert_eq!(
        macro_grain["result"]["structuredContent"]["live_gui_updated"],
        true
    );
    assert_eq!(
        macro_grain["result"]["structuredContent"]["target"],
        "grain_amount"
    );

    let macro_intensity = call_tool(
        &svc,
        4,
        "darkrune_looks",
        json!({ "action": "macro", "target": "look-intensity", "value": 0.65 }),
    );
    assert_eq!(
        macro_intensity["result"]["isError"], false,
        "{macro_intensity}"
    );
    assert_eq!(
        host.snap
            .lock()
            .unwrap()
            .recipe
            .active_look
            .as_ref()
            .unwrap()
            .intensity,
        0.65
    );
    let saved_a = PhotoMeta::load_sidecar(&photo_a).unwrap().unwrap();
    assert!(saved_a.revision > prev_rev);
    assert_eq!(saved_a.history[0].summary, "Human baseline");
    assert!(
        host.summaries
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.contains("macro"))
    );

    // 3. Built-in ID collision rejection in darkrune_looks { action: "save" }
    let builtin_coll = call_tool(
        &svc,
        5,
        "darkrune_looks",
        json!({
            "action": "save",
            "name": "Portra 400 Cotton",
            "id": "portra_400_cotton"
        }),
    );
    assert_eq!(builtin_coll["result"]["isError"], true, "{builtin_coll}");
    assert_eq!(
        builtin_coll["result"]["structuredContent"]["code"],
        "BUILTIN_ID_COLLISION"
    );

    // 4. Add a Special-8 `hard_mix` layer with Blend-If, string u64 seed > 2^53, and user:* texture
    let big_seed = "18446744073709551615";
    let add_s8 = call_tool(
        &svc,
        6,
        "darkrune_creative_stack",
        json!({
            "action": "add",
            "id": "s8_custom",
            "blend_mode": "hard_mix",
            "fill_opacity": 0.30,
            "seed": big_seed,
            "blend_if_underlying": { "black_lo": 0.05, "black_hi": 0.25, "white_lo": 0.80, "white_hi": 0.95 },
            "kind": { "type": "texture_stack", "texture_id": "user:studio_rag" }
        }),
    );
    assert_eq!(add_s8["result"]["isError"], false, "{add_s8}");
    {
        let rec = &host.snap.lock().unwrap().recipe;
        let l = rec
            .creative_layers
            .iter()
            .find(|l| l.id == "s8_custom")
            .unwrap();
        assert_eq!(l.seed, u64::MAX);
        assert_eq!(l.blend_mode, darkrune_core::BlendMode::HardMix);
        assert!(l.blend_if_underlying.is_some());
    }

    // 5. Save custom look and export_look -> verify `user_texture_dependencies` exposed!
    let save_custom = call_tool(
        &svc,
        7,
        "darkrune_looks",
        json!({ "action": "save", "name": "Studio Rag Special" }),
    );
    assert_eq!(save_custom["result"]["isError"], false, "{save_custom}");
    let out_drlook = export_dir.join("studio_rag.drlook.json");
    let exp = call_tool(
        &svc,
        8,
        "darkrune_looks",
        json!({
            "action": "export_look",
            "id": "studio_rag_special",
            "out": out_drlook
        }),
    );
    assert_eq!(exp["result"]["isError"], false, "{exp}");
    assert_eq!(
        exp["result"]["structuredContent"]["user_texture_dependencies"],
        json!(["user:studio_rag"])
    );

    // 6. darkrune_edit_photo: clear `blend_if_underlying: null` via patch.creative_ops + string u64 seed
    let edit_clear = call_tool(
        &svc,
        9,
        "darkrune_edit_photo",
        json!({
            "patch": {
                "look_seed": big_seed,
                "creative_ops": [
                    { "op": "update", "id": "s8_custom", "blend_if_underlying": null, "blend_mode": "vivid_light" }
                ]
            }
        }),
    );
    assert_eq!(edit_clear["result"]["isError"], false, "{edit_clear}");
    assert_eq!(
        edit_clear["result"]["structuredContent"]["seed_str"],
        big_seed
    );
    {
        let rec = &host.snap.lock().unwrap().recipe;
        assert_eq!(rec.look_seed, u64::MAX);
        let l = rec
            .creative_layers
            .iter()
            .find(|l| l.id == "s8_custom")
            .unwrap();
        assert!(
            l.blend_if_underlying.is_none(),
            "patch.creative_ops blend_if_underlying: null must clear Blend-If"
        );
        assert_eq!(l.blend_mode, darkrune_core::BlendMode::VividLight);
    }

    // 7. Strict raw-key guard on darkrune_edit_photo patch.creative_ops rejects unknown keys
    let bad_op = call_tool(
        &svc,
        10,
        "darkrune_edit_photo",
        json!({
            "patch": {
                "creative_ops": [
                    { "op": "update", "id": "s8_custom", "unknown_extra_key": true }
                ]
            }
        }),
    );
    assert_eq!(
        bad_op["result"]["isError"], true,
        "unknown key in patch.creative_ops must be rejected strictly: {bad_op}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
