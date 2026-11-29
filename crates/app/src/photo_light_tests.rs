use super::*;
use half::f16;
use rune_editor_core::InspectorSide;

/// Builds a synthetic 4-quadrant test linear image:
/// - Top-left: warm amber-orange
/// - Top-right: cool cyan-blue
/// - Bottom-left: emerald green
/// - Bottom-right: deep magenta-red
fn quadrant_image() -> LinearImage {
    let (w, h) = (32u32, 32u32);
    let mut rgba16f = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let rgb = match (x < w / 2, y < h / 2) {
                (true, true) => [0.95_f32, 0.42, 0.06], // Top-left: warm orange
                (false, true) => [0.06_f32, 0.48, 0.95], // Top-right: cool blue
                (true, false) => [0.08_f32, 0.85, 0.25], // Bottom-left: green
                (false, false) => [0.90_f32, 0.10, 0.55], // Bottom-right: magenta
            };
            rgba16f.push(f16::from_f32(rgb[0]));
            rgba16f.push(f16::from_f32(rgb[1]));
            rgba16f.push(f16::from_f32(rgb[2]));
            rgba16f.push(f16::from_f32(1.0));
        }
    }
    LinearImage {
        width: w,
        height: h,
        rgba16f,
        histogram_proxy: Vec::new(),
        display_name: "quadrants.raw".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

#[test]
fn flip_horizontal_and_vertical_swap_emitted_light_colors() {
    let img = quadrant_image();
    let cam = ViewportCamera::default();

    let base_sig = extract_photo_light_signature(&img, &DevelopRecipe::default(), &cam);
    // Unflipped: top-left warm orange, bottom-left green, top-right cool blue, bottom-right magenta.
    assert!(
        base_sig.left_upper.color[0] > base_sig.left_upper.color[2],
        "unflipped upper-left should be warm orange: {:?}",
        base_sig.left_upper.color
    );
    assert!(
        base_sig.left_lower.color[1] > base_sig.left_lower.color[0],
        "unflipped lower-left should be emerald green: {:?}",
        base_sig.left_lower.color
    );
    assert!(
        base_sig.right_upper.color[2] > base_sig.right_upper.color[0],
        "unflipped upper-right should be cool blue: {:?}",
        base_sig.right_upper.color
    );
    assert!(
        base_sig.right_lower.color[0] > base_sig.right_lower.color[1],
        "unflipped lower-right should be magenta: {:?}",
        base_sig.right_lower.color
    );

    // Flip horizontal: left and right edges swap colors!
    let mut flipped_h = DevelopRecipe::default();
    flipped_h.geometry.flip_h = true;
    let h_sig = extract_photo_light_signature(&img, &flipped_h, &cam);
    assert!(
        h_sig.right_upper.color[0] > h_sig.right_upper.color[2],
        "flip_h upper-right should now be warm orange: {:?}",
        h_sig.right_upper.color
    );
    assert!(
        h_sig.right_lower.color[1] > h_sig.right_lower.color[0],
        "flip_h lower-right should now be green: {:?}",
        h_sig.right_lower.color
    );
    assert!(
        h_sig.left_upper.color[2] > h_sig.left_upper.color[0],
        "flip_h upper-left should now be cool blue: {:?}",
        h_sig.left_upper.color
    );
    assert!(
        h_sig.left_lower.color[0] > h_sig.left_lower.color[1],
        "flip_h lower-left should now be magenta: {:?}",
        h_sig.left_lower.color
    );

    // Flip vertical: bottom-right magenta moves to upper-right, top-right blue moves to lower-right!
    let mut flipped_v = DevelopRecipe::default();
    flipped_v.geometry.flip_v = true;
    let v_sig = extract_photo_light_signature(&img, &flipped_v, &cam);
    assert!(
        v_sig.right_upper.color[0] > v_sig.right_upper.color[1],
        "flip_v upper-right should now be magenta: {:?}",
        v_sig.right_upper.color
    );
    assert!(
        v_sig.right_lower.color[2] > v_sig.right_lower.color[0],
        "flip_v lower-right should now be cool blue: {:?}",
        v_sig.right_lower.color
    );
}

#[test]
fn build_lights_targets_left_or_right_inspector_side() {
    let img = quadrant_image();
    let cam = ViewportCamera::default();
    let recipe = DevelopRecipe::default();
    let uniforms = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &recipe, false);
    let mut rig = PhotoLightRig::default();
    rig.update(1, &img, &recipe, &cam, &uniforms, 0.016, true);

    let photo_rect = [360.0, 60.0, 800.0, 600.0];
    let mut left_lights = Vec::new();
    rig.build_lights_into(
        &mut left_lights,
        photo_rect,
        2.0,
        AmbientLightingMode::Balanced,
        true,
        false,
        InspectorSide::Left,
    );
    assert!(left_lights.len() >= 3);
    // First two lights are upper/lower inspector-facing edge emitters anchored near left edge (px + 0.08*pw = 424).
    assert!(
        left_lights[0].pos[0] < photo_rect[0] + photo_rect[2] * 0.2,
        "Left inspector edge light must anchor on photo's left edge: {:?}",
        left_lights[0].pos
    );
    assert!(
        left_lights[0].color[0] > left_lights[0].color[2],
        "Left upper edge light should emit warm orange from top-left quadrant: {:?}",
        left_lights[0].color
    );

    let mut right_lights = Vec::new();
    rig.build_lights_into(
        &mut right_lights,
        photo_rect,
        2.0,
        AmbientLightingMode::Balanced,
        true,
        false,
        InspectorSide::Right,
    );
    assert!(right_lights.len() >= 3);
    assert!(
        right_lights[0].pos[0] > photo_rect[0] + photo_rect[2] * 0.8,
        "Right inspector edge light must anchor on photo's right edge: {:?}",
        right_lights[0].pos
    );
    assert!(
        right_lights[0].color[2] > right_lights[0].color[0],
        "Right upper edge light should emit cool blue from top-right quadrant: {:?}",
        right_lights[0].color
    );
}

#[test]
fn exposure_and_white_balance_drive_intensity_and_chroma() {
    let mut img = quadrant_image();
    // Neutral mid-gray image so WB & exposure shifts are crystal clear.
    for px in img.rgba16f.as_chunks_mut::<4>().0 {
        px[0] = f16::from_f32(0.18);
        px[1] = f16::from_f32(0.18);
        px[2] = f16::from_f32(0.18);
        px[3] = f16::from_f32(1.0);
    }
    let cam = ViewportCamera::default();

    let dark_r = DevelopRecipe {
        exposure: -2.0,
        ..Default::default()
    };
    let bright_r = DevelopRecipe {
        exposure: 1.5,
        ..Default::default()
    };

    let dark_sig = extract_photo_light_signature(&img, &dark_r, &cam);
    let bright_sig = extract_photo_light_signature(&img, &bright_r, &cam);
    assert!(
        bright_sig.right_upper.luminance > dark_sig.right_upper.luminance * 2.5,
        "exposure boost must increase emitted luminance"
    );

    let warm_r = DevelopRecipe {
        temperature: 0.85,
        ..Default::default()
    };
    let cool_r = DevelopRecipe {
        temperature: -0.85,
        ..Default::default()
    };

    let warm_sig = extract_photo_light_signature(&img, &warm_r, &cam);
    let cool_sig = extract_photo_light_signature(&img, &cool_r, &cam);
    assert!(
        warm_sig.right_upper.color[0] > warm_sig.right_upper.color[2],
        "warm WB should emit warm red-biased light: {:?}",
        warm_sig.right_upper.color
    );
    assert!(
        cool_sig.right_upper.color[2] > cool_sig.right_upper.color[0],
        "cool WB should emit cool blue-biased light: {:?}",
        cool_sig.right_upper.color
    );

    // Black & White mode must emit strictly neutral achromatic light.
    let mut bw_r = DevelopRecipe::default();
    bw_r.bw.enabled = true;
    let bw_sig = extract_photo_light_signature(&img, &bw_r, &cam);
    assert!((bw_sig.right_upper.color[0] - bw_sig.right_upper.color[1]).abs() < 0.02);
    assert!((bw_sig.right_upper.color[1] - bw_sig.right_upper.color[2]).abs() < 0.02);
}

#[test]
fn smooth_rig_animates_then_settles_and_snaps_when_headless() {
    let img = quadrant_image();
    let cam = ViewportCamera::default();
    let mut r1 = DevelopRecipe::default();
    let u1 = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &r1, false);
    let mut rig = PhotoLightRig::default();

    // First frame snaps immediately and is not animating.
    rig.update(1, &img, &r1, &cam, &u1, 0.016, false);
    assert!(!rig.animating());

    // Flip H interactively -> rig animates smoothly and converges to settled.
    r1.geometry.flip_h = true;
    let u2 = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &r1, false);
    rig.update(1, &img, &r1, &cam, &u2, 0.016, false);
    assert!(rig.animating(), "flip_h should trigger smooth light sweep");

    for _ in 0..80 {
        rig.update(1, &img, &r1, &cam, &u2, 0.016, false);
    }
    assert!(!rig.animating(), "rig should settle cleanly after ~1.2s");

    // Headless snap settles in 1 frame with zero animation.
    r1.geometry.flip_h = false;
    let u3 = DevelopUniforms::build([0.0; 4], [1280, 800], [32, 32], &cam, &r1, false);
    rig.update(1, &img, &r1, &cam, &u3, 0.016, true);
    assert!(!rig.animating());
}
