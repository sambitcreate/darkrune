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
            s.resolved_dark = sys_dark;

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
            s.resolved_dark = sys_dark;

            let mut rt = make_runtime_themed(s, size::WINDOW_DEFAULT, sys_dark);
            let label = format!("Darkroom/{nav_label} ({mode_label})");
            assert_zero_traffic_light_overlap(&rt, &label);

            let inspector = find_rect(&rt, "develop-inspector");
            assert!(
                (inspector[2] - size::INSPECTOR_W).abs() < 1.0,
                "{label}: inspector width must remain {}pt, got {inspector:?}",
                size::INSPECTOR_W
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
            s.resolved_dark = sys_dark;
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
            s.resolved_dark = sys_dark;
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
            s.resolved_dark = sys_dark;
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
