//! Golden spiral / golden triangles composition guides: enum parity, orientation algebra, and
//! registry / RecipePatch round-trips (GUI ↔ CLI ↔ MCP share these paths).

use rune_editor_core::geometry::{
    GRID_ORIENT_FLIP_H, GRID_ORIENT_FLIP_V, GRID_ORIENTATION_MASK, grid_orientation_map,
    rotate_grid_orientation,
};
use rune_editor_core::registry::{all_param_descriptors, set_param_by_str};
use rune_editor_core::{CompositionGrid, DevelopRecipe, RecipePatch, recipe_to_sparse_patch};

#[test]
fn grid_slugs_round_trip_and_uniform_packing() {
    for g in CompositionGrid::ALL {
        assert_eq!(CompositionGrid::from_cli_str(g.cli_slug()), Some(g));
    }
    assert_eq!(
        CompositionGrid::from_cli_str("fibonacci"),
        Some(CompositionGrid::GoldenSpiral)
    );
    let packed = CompositionGrid::GoldenSpiral.to_uniform_with_orientation(5);
    assert_eq!(packed, 4.0 + 8.0 * 5.0);
    // Out-of-range orientation bits are masked off.
    assert_eq!(
        CompositionGrid::GoldenTriangles.to_uniform_with_orientation(0xF9),
        5.0 + 8.0
    );
    let desc = all_param_descriptors();
    let grid = desc.iter().find(|d| d.id == "geometry.grid").unwrap();
    let values = grid.enum_values.as_ref().unwrap();
    assert!(values.iter().any(|v| v == "spiral") && values.iter().any(|v| v == "triangles"));
    assert!(desc.iter().any(|d| d.id == "geometry.grid_orientation"));
}

#[test]
fn rotation_is_a_quarter_turn_of_the_guide() {
    for o in 0..=GRID_ORIENTATION_MASK {
        let r = rotate_grid_orientation(o);
        // Four quarter turns return to the start; one never does.
        let mut x = o;
        for _ in 0..4 {
            x = rotate_grid_orientation(x);
        }
        assert_eq!(x, o);
        assert_ne!(r, o);
        // The rotated guide at p equals the original guide at R⁻¹(p) = (v, 1 − u).
        for &(u, v) in &[(0.2_f32, 0.9_f32), (0.55, 0.15), (0.8, 0.4)] {
            let a = grid_orientation_map(r, u, v);
            let b = grid_orientation_map(o, v, 1.0 - u);
            assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
        }
    }
    // Flip bits mirror the guide in screen space.
    assert_eq!(
        grid_orientation_map(GRID_ORIENT_FLIP_H, 0.25, 0.5),
        (0.75, 0.5)
    );
    assert_eq!(
        grid_orientation_map(GRID_ORIENT_FLIP_V, 0.25, 0.1),
        (0.25, 0.9)
    );
}

#[test]
fn registry_and_patch_set_orientation_with_bounds() {
    let mut r = DevelopRecipe::default();
    set_param_by_str(&mut r, "geometry.grid", "spiral", false, None).unwrap();
    set_param_by_str(&mut r, "geometry.grid_orientation", "6", false, None).unwrap();
    assert_eq!(r.geometry.grid, CompositionGrid::GoldenSpiral);
    assert_eq!(r.geometry.grid_orientation, 6);
    set_param_by_str(&mut r, "geometry.grid_orientation", "3", true, None).unwrap();
    assert_eq!(r.geometry.grid_orientation, 1, "delta wraps mod 8");
    assert!(set_param_by_str(&mut r, "geometry.grid_orientation", "8", false, None).is_err());
    assert!(set_param_by_str(&mut r, "geometry.grid_orientation", "x", false, None).is_err());

    // Sparse patch round-trip carries the orientation.
    let patch = recipe_to_sparse_patch(&r);
    let mut back = DevelopRecipe::default();
    patch.apply_to(&mut back, None).unwrap();
    assert_eq!(back.geometry.grid_orientation, 1);

    // Untrusted patch JSON is masked into range.
    let p: RecipePatch =
        serde_json::from_str(r#"{"geometry":{"grid":"GoldenTriangles","grid_orientation":255}}"#)
            .unwrap();
    let mut t = DevelopRecipe::default();
    p.apply_to(&mut t, None).unwrap();
    assert_eq!(t.geometry.grid, CompositionGrid::GoldenTriangles);
    assert_eq!(t.geometry.grid_orientation, 7);

    // Old sidecars without the field still load.
    let mut json = serde_json::to_value(DevelopRecipe::default()).unwrap();
    json["geometry"]
        .as_object_mut()
        .unwrap()
        .remove("grid_orientation");
    let old: DevelopRecipe = serde_json::from_value(json).unwrap();
    assert_eq!(old.geometry.grid_orientation, 0);
}
