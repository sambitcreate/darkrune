use super::scroll_tests::{find_first_child_rect, find_rect};
use super::*;
use rune::{ChromeInsets, Env, Runtime, ScrollBars};

fn make_runtime_themed(state: AppState, size: (f32, f32), system_dark: bool) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, view, size, Env::new(system_dark, 1.0));
    #[allow(clippy::field_reassign_with_default)]
    let insets = {
        let mut i = ChromeInsets::default();
        i.leading = 78.0;
        i.height = size::TITLEBAR_H;
        i
    };
    rt.set_chrome_insets(insets);
    rt.set_system_scroll_bars(ScrollBars::Always);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn rects_intersect(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] - 0.5
        && a[0] + a[2] > b[0] + 0.5
        && a[1] < b[1] + b[3] - 0.5
        && a[1] + a[3] > b[1] + 0.5
}

fn assert_zero_traffic_light_overlap(rt: &Runtime<AppState>, scene_label: &str) {
    // macOS close/min/zoom traffic light buttons sit inside [16, 17, 54, 14]
    // (with close button at [16, 17, 14, 14]).
    let traffic_close = [16.0_f32, 17.0, 14.0, 14.0];
    let traffic_cluster = [16.0_f32, 17.0, 54.0, 14.0];

    let toolbar_left = find_rect(rt, "toolbar-left");
    assert!(
        !rects_intersect(toolbar_left, traffic_close)
            && !rects_intersect(toolbar_left, traffic_cluster),
        "{scene_label}: toolbar-left ({toolbar_left:?}) overlaps macOS traffic lights ({traffic_cluster:?})"
    );
    assert!(
        toolbar_left[0] >= 78.0,
        "{scene_label}: toolbar-left ({toolbar_left:?}) must clear leading chrome inset (78pt)"
    );

    // Every keyed interactive/content panel (excluding full-window/titlebar wrappers) must not intersect traffic lights.
    for elem in rt.elements() {
        let Some(key) = elem.key.as_deref() else {
            continue;
        };
        if matches!(
            key,
            "root" | "kit-root" | "app-root" | "top-toolbar" | "titlebar" | "toolbar-band"
        ) {
            continue;
        }
        // Full-window backdrop or full-width titlebar band is allowed to span y=0..TITLEBAR_H;
        // every interactive control & sub-panel must clear the traffic lights.
        if elem.rect[0] < 1.0
            && elem.rect[1] < 1.0
            && elem.rect[2] >= 900.0
            && (elem.rect[3] <= size::TITLEBAR_H + 1.0 || elem.rect[3] >= 500.0)
        {
            continue;
        }
        assert!(
            !rects_intersect(elem.rect, traffic_close)
                && !rects_intersect(elem.rect, traffic_cluster),
            "{scene_label}: element {key:?} ({:?}) overlaps macOS traffic lights ({traffic_cluster:?})",
            elem.rect
        );
    }
}

#[test]
fn settings_all_sections_layout_scroll_and_clear_traffic_lights_in_light_and_dark() {
    use crate::ui::ThemeMode;

    type SectionSpec = (&'static str, fn(&mut AppState), &'static [&'static str]);
    let sections: &[SectionSpec] = &[
        (
            "Appearance & UI",
            |s| {
                s.show_settings = true;
                s.settings_section = SettingsSection::Appearance;
            },
            &[
                "settings-appearance-theme",
                "settings-appearance-style-lab",
                "settings-appearance-preview",
                "settings-appearance-ergonomics",
            ],
        ),
        (
            "Workflow & Capture",
            |s| {
                s.show_settings = true;
                s.settings_section = SettingsSection::Workflow;
            },
            &["settings-proof-margin-card"],
        ),
        (
            "Shortcuts",
            scene_settings_shortcuts,
            &["shortcut-row-loupe", "shortcut-btn-loupe"],
        ),
        (
            "AI Models",
            scene_settings_ai_models,
            &[
                "settings-ai-engine-card",
                "settings-ai-engine-pills",
                "settings-ai-model-apple-vision",
                "settings-ai-footer-card",
            ],
        ),
        (
            "Local MCP",
            scene_settings,
            &["settings-mcp-master", "settings-mcp-connect"],
        ),
    ];

    for &(mode_label, theme_mode, sys_dark) in &[
        ("Light", ThemeMode::Light, false),
        ("Dark", ThemeMode::Dark, true),
    ] {
        for &(sec_label, setup, required_keys) in sections {
            let mut s = AppState::default();
            setup(&mut s);
            s.appearance.theme_mode = theme_mode;

            // Use a compact 520pt window height so even compact sections like Workflow & Capture
            // overflow the viewport and exercise vertical scrolling cleanly.
            let mut rt = make_runtime_themed(s, (size::WINDOW_MIN.0, 520.0), sys_dark);
            let label = format!("Settings/{sec_label} ({mode_label})");
            assert_zero_traffic_light_overlap(&rt, &label);

            let sidebar = find_rect(&rt, "settings-sidebar");
            assert!(
                sidebar[1] >= size::TITLEBAR_H - 0.5,
                "{label}: sidebar must sit below titlebar, got {sidebar:?}"
            );
            // Every descendant inside `settings-sidebar` (including `TextInput` search box) must
            // stay strictly inside the sidebar's horizontal bounds without overflowing into content.
            let elems = rt.elements();
            let sidebar_path = elems
                .iter()
                .find(|e| e.key.as_deref() == Some("settings-sidebar"))
                .unwrap()
                .path
                .clone();
            let sidebar_prefix = format!("{sidebar_path}/");
            for child in elems.iter().filter(|e| e.path.starts_with(&sidebar_prefix)) {
                assert!(
                    child.rect[0] + child.rect[2] <= sidebar[0] + sidebar[2] + 0.5,
                    "{label}: sidebar descendant {:?} ({:?}) overflows sidebar right edge ({})",
                    child.key.as_deref().unwrap_or(child.path.as_str()),
                    child.rect,
                    sidebar[0] + sidebar[2]
                );
            }

            for &key in required_keys {
                let r = find_rect(&rt, key);
                assert!(
                    r[2] > 20.0 && r[3] >= 18.0,
                    "{label}: {key} non-zero rect: {r:?}"
                );
                assert!(
                    r[0] >= sidebar[0] + sidebar[2] - 0.5,
                    "{label}: {key} ({r:?}) overlaps sidebar ({sidebar:?})"
                );
                assert!(
                    r[1] >= size::TITLEBAR_H - 0.5,
                    "{label}: {key} ({r:?}) overlaps titlebar"
                );
            }

            let vp = find_rect(&rt, "settings-scroll");
            let before = find_first_child_rect(&rt, "settings-scroll");
            assert!(
                before[3] > vp[3] + 20.0,
                "{label}: settings content ({}) must exceed WINDOW_MIN viewport ({})",
                before[3],
                vp[3],
            );
            rt.wheel_event(
                WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5),
            );
            for _ in 0..20 {
                rt.frame(1.0 / 60.0);
            }
            let after = find_first_child_rect(&rt, "settings-scroll");
            assert!(
                after[1] < before[1] - 40.0,
                "{label}: did not scroll vertically: before={before:?} after={after:?}"
            );
        }
    }
}

#[test]
fn darkroom_inspector_rail_and_tabs_light_dark_plus_secondary_views() {
    use crate::ui::{InspectorNavStyle, ThemeMode};

    // 1. Darkroom Inspector in both Rail and Tabs nav modes, across Light & Dark
    for &(mode_label, theme_mode, sys_dark) in &[
        ("Light", ThemeMode::Light, false),
        ("Dark", ThemeMode::Dark, true),
    ] {
        for &(nav_label, nav_style, nav_key) in &[
            ("Rail", InspectorNavStyle::Rail, "inspector-icon-rail"),
            ("Tabs", InspectorNavStyle::Tabs, "inspector-tabs"),
        ] {
            let mut s = AppState::default();
            scene_editorial(&mut s);
            s.levels_open = true;
            s.curve_open = true;
            s.appearance.theme_mode = theme_mode;
            s.appearance.inspector_nav = nav_style;

            let mut rt = make_runtime_themed(s, size::WINDOW_DEFAULT, sys_dark);
            let label = format!("Darkroom/{nav_label} ({mode_label})");
            assert_zero_traffic_light_overlap(&rt, &label);

            let inspector = find_rect(&rt, "develop-inspector");
            assert!(
                (inspector[2] - size::INSPECTOR_W).abs() < 1.0,
                "{label}: inspector width must remain {}pt, got {inspector:?}",
                size::INSPECTOR_W
            );
            assert!(
                inspector[0] < 1.0,
                "{label}: default Left dock inspector must anchor at x=0, got {inspector:?}"
            );
            let nav_rect = find_rect(&rt, nav_key);
            assert!(
                nav_rect[2] > 30.0 && nav_rect[3] >= 24.0,
                "{label}: {nav_key} must render cleanly, got {nav_rect:?}"
            );
            assert!(
                nav_rect[0] >= inspector[0] - 0.5
                    && nav_rect[0] + nav_rect[2] <= inspector[0] + inspector[2] + 0.5,
                "{label}: {nav_key} ({nav_rect:?}) must stay inside inspector ({inspector:?})"
            );

            let vp = find_rect(&rt, "inspector-scroll");
            if nav_style == InspectorNavStyle::Rail {
                assert!(
                    nav_rect[0] < vp[0],
                    "{label}: Left dock rail ({nav_rect:?}) must sit to the left of content ({vp:?})"
                );
            }
            let before = find_rect(&rt, "inspector-tabpanel");
            assert!(
                before[3] > vp[3] + 20.0,
                "{label}: inspector content ({}) must exceed viewport ({})",
                before[3],
                vp[3],
            );
            assert!(
                before[2] <= vp[2] + 1.0,
                "{label}: inspector content width ({}) must not overflow viewport ({})",
                before[2],
                vp[2],
            );

            rt.wheel_event(
                WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5),
            );
            for _ in 0..20 {
                rt.frame(1.0 / 60.0);
            }
            let after = find_rect(&rt, "inspector-tabpanel");
            assert!(
                after[1] < before[1] - 40.0,
                "{label}: inspector did not scroll: before={before:?} after={after:?}"
            );
        }

        // 2. Export pane in Light & Dark
        {
            let mut s = AppState::default();
            scene_export_recipes(&mut s);
            s.appearance.theme_mode = theme_mode;
            // Use a compact 520pt window height so even compact sections like Workflow & Capture
            // overflow the viewport and exercise vertical scrolling cleanly.
            let mut rt = make_runtime_themed(s, (size::WINDOW_MIN.0, 520.0), sys_dark);
            let label = format!("Export ({mode_label})");
            assert_zero_traffic_light_overlap(&rt, &label);
            let vp = find_rect(&rt, "export-scroll");
            let before = find_first_child_rect(&rt, "export-scroll");
            assert!(before[3] > vp[3] + 20.0);
            rt.wheel_event(
                WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5),
            );
            for _ in 0..20 {
                rt.frame(1.0 / 60.0);
            }
            let after = find_first_child_rect(&rt, "export-scroll");
            assert!(
                after[1] < before[1] - 40.0,
                "{label}: export did not scroll"
            );
        }

        // 3. Grid Browser in Light & Dark
        {
            let mut s = AppState::default();
            scene_grid_browser(&mut s);
            s.appearance.theme_mode = theme_mode;
            while s.catalog.entries.len() < 16 {
                let mut dup = s.catalog.entries[0].clone();
                let n = s.catalog.entries.len();
                dup.path = std::path::PathBuf::from(format!("Frame_{n:03}.ARW"));
                s.catalog.entries.push(dup);
            }
            let mut rt = make_runtime_themed(s, size::WINDOW_DEFAULT, sys_dark);
            let label = format!("Browser ({mode_label})");
            assert_zero_traffic_light_overlap(&rt, &label);
            let vp = find_rect(&rt, "grid-browser-scroll");
            let before = find_rect(&rt, "grid-browser-cards");
            assert!(before[3] > vp[3] + 20.0);
            rt.wheel_event(
                WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5),
            );
            for _ in 0..20 {
                rt.frame(1.0 / 60.0);
            }
            let after = find_rect(&rt, "grid-browser-cards");
            assert!(
                after[1] < before[1] - 40.0,
                "{label}: grid browser did not scroll"
            );
        }

        // 4. Filmstrip in Light & Dark
        {
            let mut s = AppState::default();
            scene_filmstrip(&mut s);
            s.appearance.theme_mode = theme_mode;
            while s.catalog.entries.len() < 12 {
                let mut dup = s.catalog.entries[0].clone();
                let n = s.catalog.entries.len();
                dup.path = std::path::PathBuf::from(format!("Strip_{n:03}.ARW"));
                s.catalog.entries.push(dup);
            }
            let mut rt = make_runtime_themed(s, size::WINDOW_DEFAULT, sys_dark);
            let label = format!("Filmstrip ({mode_label})");
            assert_zero_traffic_light_overlap(&rt, &label);
            let vp = find_rect(&rt, "filmstrip-scroll");
            let before = find_rect(&rt, "filmstrip-items");
            assert!(before[2] > vp[2] + 50.0);
            rt.wheel_event(
                WheelEvent::new(-240.0, 0.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5),
            );
            for _ in 0..20 {
                rt.frame(1.0 / 60.0);
            }
            let after = find_rect(&rt, "filmstrip-items");
            assert!(
                after[0] < before[0] - 40.0,
                "{label}: filmstrip did not scroll horizontally"
            );
        }
    }
}

#[test]
fn audit_perf_and_dead_ui_regressions() {
    use crate::state::{CursorColorReadout, InspectorTab, PersistedAppSettings};
    use crate::ui::AmbientLightingMode;
    use rune::ChromeInsets;
    use rune_editor_core::{CompositionGrid, CropAspect};

    // 1. Live slider drag moves isolate inspector rebuilds from toolbar, filmstrip & status bar.
    let mut s = AppState::default();
    s.update_slider_inner(false, true, |r| r.exposure = 0.25); // transitions clean -> dirty once
    let insets = ChromeInsets::default();
    let tb_before = s.toolbar_region_key(insets);
    let fs_before = s.filmstrip_region_key();
    let st_before = s.status_region_key();
    let insp_rev_before = s.ui_inspector_rev;

    s.update_slider_inner(false, true, |r| r.exposure = 0.55);
    assert_eq!(
        s.toolbar_region_key(insets),
        tb_before,
        "live slider drag must not invalidate toolbar region"
    );
    assert_eq!(
        s.filmstrip_region_key(),
        fs_before,
        "live slider drag must not invalidate filmstrip region"
    );
    assert_eq!(
        s.status_region_key(),
        st_before,
        "live slider drag must not invalidate status bar region"
    );
    assert!(
        s.ui_inspector_rev > insp_rev_before,
        "live slider drag must bump inspector rev"
    );

    // 2. Cursor hover does not invalidate inspector controls on Color tab or closed Curve,
    //    but still updates when Light tab + Tone Curve is open for live tonal indicator.
    s.active_tab = InspectorTab::Light;
    s.curve_open = false;
    let key_no_curve = s.inspector_controls_region_key();
    s.cursor_readout = Some(CursorColorReadout {
        rgb8: [180, 120, 60],
        hsl: [30.0, 50.0, 47.0],
        lab: [55.0, 18.0, 40.0],
    });
    assert_eq!(
        s.inspector_controls_region_key(),
        key_no_curve,
        "hovering photo must not invalidate closed-curve Light tab controls"
    );
    s.curve_open = true;
    let key_curve_a = s.inspector_controls_region_key();
    s.cursor_readout = Some(CursorColorReadout {
        rgb8: [40, 40, 40],
        hsl: [0.0, 0.0, 15.0],
        lab: [16.0, 0.0, 0.0],
    });
    assert_ne!(
        s.inspector_controls_region_key(),
        key_curve_a,
        "hovering photo with curve open must update live tonal indicator"
    );

    // 3. Crop aspect preset changes invalidate inspector controls region key.
    s.active_tab = InspectorTab::Crop;
    let crop_k0 = s.inspector_controls_region_key();
    s.recipe.geometry.aspect_preset = CropAspect::ALL[1];
    assert_ne!(
        s.inspector_controls_region_key(),
        crop_k0,
        "CropAspect change must invalidate inspector controls key"
    );

    // 4. Composition Grid is off on clean launch, and counts as active outside Crop mode when enabled.
    s.camera.crop_mode = false;
    s.camera.grid_overlay_always = false;
    s.recipe.geometry.grid = CompositionGrid::RuleOfThirds;
    let base_ov = s.active_overlay_count();
    assert_eq!(
        base_ov, 0,
        "default launch must stay clean with 0 active overlays"
    );
    s.camera.grid_overlay_always = true;
    assert_eq!(
        s.active_overlay_count(),
        1,
        "Composition Grid must count as active overlay outside Crop mode once enabled"
    );

    // 5. Persisted settings JSON preview uses canonical PersistedAppSettings serializer.
    s.appearance.ambient_lighting = AmbientLightingMode::Studio;
    s.hot_folder_style = Some("classic_chrome".to_owned());
    let json = s.persisted_settings().to_json_pretty();
    let parsed = PersistedAppSettings::from_json_str(&json, s.mcp_settings.clone());
    assert_eq!(
        parsed.appearance.ambient_lighting,
        AmbientLightingMode::Studio
    );
    assert_eq!(parsed.hot_folder_style.as_deref(), Some("classic_chrome"));
    assert!(json.contains("\"ambient_lighting\": \"studio\""));
}

#[test]
fn inspector_left_default_and_right_dock_layout_bounds() {
    let win_w = size::WINDOW_DEFAULT.0;

    // 1. Default Left dock: inspector pinned to left edge, icon rail on outer left of content
    let mut s_left = AppState::default();
    scene_editorial(&mut s_left);
    assert_eq!(s_left.workspace.config.inspector_side, InspectorSide::Left);
    let rt_left = make_runtime_themed(s_left, size::WINDOW_DEFAULT, true);
    assert_zero_traffic_light_overlap(&rt_left, "InspectorLeft");
    let insp_l = find_rect(&rt_left, "develop-inspector");
    let rail_l = find_rect(&rt_left, "inspector-icon-rail");
    let content_l = find_rect(&rt_left, "inspector-scroll");
    assert!(
        insp_l[0] < 1.0,
        "Left inspector must start at x=0: {insp_l:?}"
    );
    assert!(
        rail_l[0] < content_l[0],
        "Left dock rail ({rail_l:?}) must sit left of content ({content_l:?})"
    );

    // 2. Right dock: inspector pinned to right edge, icon rail on outer right of content
    let mut s_right = AppState::default();
    scene_inspector_right(&mut s_right);
    assert_eq!(
        s_right.workspace.config.inspector_side,
        InspectorSide::Right
    );
    let rt_right = make_runtime_themed(s_right, size::WINDOW_DEFAULT, true);
    assert_zero_traffic_light_overlap(&rt_right, "InspectorRight");
    let insp_r = find_rect(&rt_right, "develop-inspector");
    let rail_r = find_rect(&rt_right, "inspector-icon-rail");
    let content_r = find_rect(&rt_right, "inspector-scroll");
    assert!(
        insp_r[0] + insp_r[2] >= win_w - 1.0,
        "Right inspector must align to window right edge ({win_w}): {insp_r:?}"
    );
    assert!(
        rail_r[0] > content_r[0],
        "Right dock rail ({rail_r:?}) must sit right of content ({content_r:?})"
    );
}
