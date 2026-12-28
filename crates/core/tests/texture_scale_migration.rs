//! Edits saved before schema version 2 stored texture `scale` as tiles per short edge. They must
//! open with the same pattern size, everywhere a recipe can be embedded.

use darkrune_core::creative::{BlendMode, CreativeLayer, CreativeLayerKind, TextureStackMode};
use darkrune_core::{
    BATCH_SCHEMA_VERSION, BatchJob, CreativeLook, DevelopRecipe, EditActor, EditOp,
    LOOK_SCHEMA_VERSION, PhotoMeta, RECIPE_SCHEMA_VERSION, RecipePatch, UserStyle,
    texture_sampling,
};
use serde_json::{Value, json};

fn legacy_layers() -> Value {
    json!([
        {
            "id": "a", "name": "Paper", "blend_mode": "hard_mix",
            "kind": {
                "type": "texture_stack", "texture_id": "paper_cotton_rag", "scale": 1.0,
                "mode": {"mode": "custom", "passes": [
                    {"texture_id": "grain_fine_35mm", "blend_mode": "screen", "scale": 2.0}
                ]}
            }
        },
        {
            "id": "b", "name": "Base",
            "kind": {"type": "base_substrate", "paper_texture_id": "paper_laid_vertical", "scale": 2.0}
        }
    ])
}

fn legacy_recipe() -> Value {
    let mut recipe = serde_json::to_value(DevelopRecipe::default()).unwrap();
    recipe["schema_version"] = json!(1);
    recipe["creative_layers"] = legacy_layers();
    recipe
}

/// Each scale must reproduce the old tile size, `1 / old` of the short edge.
fn assert_migrated(layers: &[CreativeLayer]) {
    let covers = |id: &str, scale: f32| texture_sampling(id).tile_span * scale;
    let CreativeLayerKind::TextureStack {
        texture_id,
        scale,
        mode: TextureStackMode::Custom { passes },
        ..
    } = &layers[0].kind
    else {
        panic!("texture stack expected: {:?}", layers[0]);
    };
    assert!((covers(texture_id, *scale) - 1.0).abs() < 1e-5);
    assert!((covers(&passes[0].texture_id, passes[0].scale) - 0.5).abs() < 1e-5);
    assert_eq!(layers[0].blend_mode, BlendMode::Normal, "v1 ignored it");
    let CreativeLayerKind::BaseSubstrate {
        paper_texture_id,
        scale,
        ..
    } = &layers[1].kind
    else {
        panic!("base substrate expected: {:?}", layers[1]);
    };
    assert!((covers(paper_texture_id, *scale) - 0.5).abs() < 1e-5);
}

#[test]
fn legacy_recipe_is_converted_once() {
    let recipe: DevelopRecipe = serde_json::from_value(legacy_recipe()).unwrap();
    assert_eq!(recipe.schema_version, RECIPE_SCHEMA_VERSION);
    assert_migrated(&recipe.creative_layers);

    let again: DevelopRecipe =
        serde_json::from_str(&serde_json::to_string(&recipe).unwrap()).unwrap();
    assert_eq!(again, recipe, "current recipes load unchanged");
}

#[test]
fn legacy_sidecar_converts_active_recipe_variants_and_history() {
    let mut meta = PhotoMeta::default();
    meta.new_variant(None);
    let mut sidecar = serde_json::to_value(&meta).unwrap();
    sidecar["recipe"] = legacy_recipe();
    let variants = sidecar["variants"].as_array_mut().expect("variants");
    assert!(!variants.is_empty());
    for v in variants {
        v["recipe"] = legacy_recipe();
    }
    sidecar["history"] = json!([{
        "id": 1, "timestamp_unix_s": 0, "actor": EditActor::Human, "summary": "edit",
        "recipe_before": legacy_recipe()
    }]);
    let loaded = PhotoMeta::from_sidecar_json(&sidecar.to_string()).unwrap();
    assert_migrated(&loaded.recipe.creative_layers);
    for v in &loaded.variants {
        assert_migrated(&v.recipe.creative_layers);
    }
    let before = loaded.history[0].recipe_before.as_ref().expect("recipe");
    assert_migrated(&before.creative_layers);

    let bare = PhotoMeta::from_sidecar_json(&legacy_recipe().to_string()).unwrap();
    assert_migrated(&bare.recipe.creative_layers);
}

#[test]
fn legacy_look_file_is_converted_and_current_one_is_not() {
    let look = json!({
        "schema_version": 1, "id": "mine", "name": "Mine", "creative_layers": legacy_layers()
    });
    let loaded: CreativeLook = serde_json::from_value(look.clone()).unwrap();
    assert_eq!(loaded.schema_version, LOOK_SCHEMA_VERSION);
    assert_migrated(&loaded.creative_layers);

    let mut current = look;
    current["schema_version"] = json!(LOOK_SCHEMA_VERSION);
    let loaded: CreativeLook = serde_json::from_value(current).unwrap();
    assert!(matches!(
        loaded.creative_layers[0].kind,
        CreativeLayerKind::TextureStack { scale: 1.0, .. }
    ));
    assert_eq!(loaded.creative_layers[0].blend_mode, BlendMode::HardMix);
}

#[test]
fn legacy_user_style_without_a_version_is_converted() {
    let style: UserStyle = serde_json::from_value(json!({
        "name": "Mine", "groups": ["creative"], "patch": {"creative_layers": legacy_layers()}
    }))
    .unwrap();
    assert_migrated(style.patch.creative_layers.as_ref().unwrap());
    let again: UserStyle = serde_json::from_str(&serde_json::to_string(&style).unwrap()).unwrap();
    assert_eq!(again, style);
}

#[test]
fn legacy_look_file_without_a_version_is_converted() {
    let look: CreativeLook = serde_json::from_value(json!({
        "id": "mine", "name": "Mine", "creative_layers": legacy_layers()
    }))
    .unwrap();
    assert_migrated(&look.creative_layers);
}

/// The legacy layers as operations: the first replaces an existing layer, the second is new.
fn legacy_ops() -> Value {
    let layers = legacy_layers();
    json!([
        {"op": "update", "id": "a", "blend_mode": "hard_mix", "kind": layers[0]["kind"]},
        {"op": "add", "layer": layers[1]}
    ])
}

fn assert_ops_migrated(patch: &RecipePatch) {
    let mut recipe = DevelopRecipe {
        creative_layers: vec![CreativeLayer::new(
            "a",
            "Paper",
            serde_json::from_value(json!({"type": "texture_stack"})).unwrap(),
        )],
        ..DevelopRecipe::default()
    };
    patch.apply_to(&mut recipe, None).unwrap();
    assert_migrated(&recipe.creative_layers);
}

#[test]
fn legacy_style_operations_are_converted() {
    let style: UserStyle = serde_json::from_value(json!({
        "name": "Mine", "groups": ["creative"], "patch": {"creative_ops": legacy_ops()}
    }))
    .unwrap();
    assert_ops_migrated(&style.patch);
}

#[test]
fn legacy_batch_manifest_is_converted_and_current_one_is_not() {
    let manifest = |version: u32| -> BatchJob {
        serde_json::from_value(json!({
            "schema_version": version,
            "inputs": {"paths": ["a.jpg"]},
            "pipeline": [{"ops": [
                {"op": "patch", "creative_layers": legacy_layers()},
                {"op": "patch", "creative_ops": legacy_ops()}
            ]}]
        }))
        .unwrap()
    };
    let patches = |job: &BatchJob| -> Vec<RecipePatch> {
        (job.pipeline[0].ops.iter())
            .map(|op| match op {
                EditOp::Patch(patch) => (**patch).clone(),
                other => panic!("patch expected: {other:?}"),
            })
            .collect()
    };
    let legacy = manifest(1);
    assert_eq!(legacy.schema_version, BATCH_SCHEMA_VERSION);
    let legacy = patches(&legacy);
    assert_migrated(legacy[0].creative_layers.as_ref().unwrap());
    assert_ops_migrated(&legacy[1]);

    let current = patches(&manifest(BATCH_SCHEMA_VERSION));
    assert!(matches!(
        current[0].creative_layers.as_ref().unwrap()[0].kind,
        CreativeLayerKind::TextureStack { scale: 1.0, .. }
    ));
}
