use super::*;
use rune::{ChromeInsets, Env, Runtime, ScrollBars};

fn find_rect(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element with key {key:?}"))
        .rect
}

fn find_first_child_rect(rt: &Runtime<AppState>, parent_key: &str) -> [f32; 4] {
    let elems = rt.elements();
    let parent_path = elems
        .iter()
        .find(|e| e.key.as_deref() == Some(parent_key))
        .unwrap_or_else(|| panic!("missing element with key {parent_key:?}"))
        .path
        .clone();
    let prefix = format!("{parent_path}/");
    elems
        .into_iter()
        .find(|e| {
            e.path
                .strip_prefix(&prefix)
                .is_some_and(|rest| !rest.contains('/'))
        })
        .unwrap_or_else(|| panic!("missing direct child of {parent_key:?}"))
        .rect
}

fn make_runtime(state: AppState, size: (f32, f32)) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.set_system_scroll_bars(ScrollBars::Always);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn right_inspector_scrolls_vertically_across_tabs_and_reaches_bottom() {
    type TabSetup = (&'static str, fn(&mut AppState));
    let tabs: &[TabSetup] = &[
        ("Light", |s| {
            scene_editorial(s);
            s.active_tab = InspectorTab::Light;
            s.levels_open = true;
            s.curve_open = true;
        }),
        ("Color", |s| {
            scene_color(s);
            s.active_tab = InspectorTab::Color;
            s.color_balance_open = true;
            s.hsl_open = true;
            s.bw_open = true;
        }),
        ("Detail", |s| {
            scene_detail(s);
            s.active_tab = InspectorTab::Detail;
            s.clarity_open = true;
            s.sharpen_open = true;
            s.grain_open = true;
            s.vignette_open = true;
        }),
        ("Crop/Lens", |s| {
            scene_lens_keystone(s);
            s.active_tab = InspectorTab::Crop;
            s.crop_open = true;
            s.rotate_open = true;
            s.keystone_open = true;
            s.lens_open = true;
            s.grid_open = true;
        }),
        ("Layers", |s| {
            scene_layers_mask(s);
            s.heal_open = true;
        }),
        ("Style", |s| {
            scene_clipboard_styles(s);
            s.variants_open = true;
            s.styles_open = true;
            s.user_styles_open = true;
            s.clipboard_open = true;
        }),
    ];

    for &(label, setup) in tabs {
        let mut state = AppState::default();
        setup(&mut state);
        let mut rt = make_runtime(state, size::WINDOW_DEFAULT);

        let vp = find_rect(&rt, "inspector-scroll");
        let content_before = find_rect(&rt, "inspector-tabpanel");
        let bar = find_rect(&rt, "scroll-bar");

        assert!(
            content_before[3] > vp[3] + 20.0,
            "{label} tab content ({}) must exceed inspector-scroll viewport ({}) rather than being clamped",
            content_before[3],
            vp[3],
        );
        assert!(
            bar[3] > 100.0,
            "{label} tab scroll-bar must be visible with non-zero height, got {bar:?}",
        );

        let cx = vp[0] + vp[2] * 0.5;
        let cy = vp[1] + vp[3] * 0.5;
        let initial_zoom = rt.state.camera.zoom;

        // Scroll down in steps until the bottom of content is visible.
        for _ in 0..8 {
            rt.wheel_event(WheelEvent::new(0.0, -240.0).at(cx, cy));
            rt.frame(1.0 / 60.0);
        }
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }

        let content_after = find_rect(&rt, "inspector-tabpanel");
        assert!(
            content_after[1] < content_before[1] - 100.0,
            "{label} tab did not scroll on wheel: before={content_before:?} after={content_after:?}",
        );
        let content_bottom = content_after[1] + content_after[3];
        let vp_bottom = vp[1] + vp[3];
        assert!(
            content_bottom <= vp_bottom + 1.5,
            "{label} tab could not scroll all the way to bottom: content_bottom={content_bottom} vp_bottom={vp_bottom}",
        );
        assert_eq!(
            rt.state.camera.zoom, initial_zoom,
            "wheeling over {label} inspector must not affect viewport camera zoom",
        );
    }
}

#[test]
fn settings_export_browser_and_filmstrip_scroll() {
    // 1. Settings pane vertical scroll (short window height).
    {
        let mut state = AppState::default();
        scene_settings_shortcuts(&mut state);
        let mut rt = make_runtime(state, size::WINDOW_MIN);
        let vp = find_rect(&rt, "settings-scroll");
        let before = find_first_child_rect(&rt, "settings-scroll");
        assert!(
            before[3] > vp[3] + 20.0,
            "settings content ({}) must exceed viewport ({})",
            before[3],
            vp[3],
        );
        rt.wheel_event(WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        let after = find_first_child_rect(&rt, "settings-scroll");
        assert!(
            after[1] < before[1] - 50.0,
            "settings pane did not scroll: before={before:?} after={after:?}",
        );
    }

    // 2. Export pane vertical scroll (short window height).
    {
        let mut state = AppState::default();
        scene_export_recipes(&mut state);
        let mut rt = make_runtime(state, size::WINDOW_MIN);
        let vp = find_rect(&rt, "export-scroll");
        let before = find_first_child_rect(&rt, "export-scroll");
        assert!(
            before[3] > vp[3] + 20.0,
            "export content ({}) must exceed viewport ({})",
            before[3],
            vp[3],
        );
        rt.wheel_event(WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        let after = find_first_child_rect(&rt, "export-scroll");
        assert!(
            after[1] < before[1] - 50.0,
            "export pane did not scroll: before={before:?} after={after:?}",
        );
    }

    // 3. Grid browser vertical scroll with >12 photos (4+ rows).
    {
        let mut state = AppState::default();
        scene_grid_browser(&mut state);
        while state.catalog.entries.len() < 16 {
            let mut dup = state.catalog.entries[0].clone();
            let n = state.catalog.entries.len();
            dup.path = std::path::PathBuf::from(format!("Frame_{n:03}.ARW"));
            state.catalog.entries.push(dup);
        }
        let mut rt = make_runtime(state, size::WINDOW_DEFAULT);
        let vp = find_rect(&rt, "grid-browser-scroll");
        let before = find_rect(&rt, "grid-browser-cards");
        assert!(
            before[3] > vp[3] + 20.0,
            "grid browser content ({}) must exceed viewport ({})",
            before[3],
            vp[3],
        );
        rt.wheel_event(WheelEvent::new(0.0, -240.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        let after = find_rect(&rt, "grid-browser-cards");
        assert!(
            after[1] < before[1] - 50.0,
            "grid browser did not scroll: before={before:?} after={after:?}",
        );
    }

    // 4. Filmstrip horizontal scroll with >10 photos.
    {
        let mut state = AppState::default();
        scene_filmstrip(&mut state);
        while state.catalog.entries.len() < 12 {
            let mut dup = state.catalog.entries[0].clone();
            let n = state.catalog.entries.len();
            dup.path = std::path::PathBuf::from(format!("Strip_{n:03}.ARW"));
            state.catalog.entries.push(dup);
        }
        let mut rt = make_runtime(state, size::WINDOW_DEFAULT);
        let vp = find_rect(&rt, "filmstrip-scroll");
        let before = find_rect(&rt, "filmstrip-items");
        assert!(
            before[2] > vp[2] + 50.0,
            "filmstrip items ({}) must exceed horizontal viewport ({})",
            before[2],
            vp[2],
        );
        rt.wheel_event(WheelEvent::new(-240.0, 0.0).at(vp[0] + vp[2] * 0.5, vp[1] + vp[3] * 0.5));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        let after = find_rect(&rt, "filmstrip-items");
        assert!(
            after[0] < before[0] - 50.0,
            "filmstrip did not scroll horizontally: before={before:?} after={after:?}",
        );
    }
}

#[test]
fn studio_airy_overlays_and_info_popover_render_cleanly() {
    // 1. Overlays popover renders below titlebar and clears macOS traffic lights
    let s = AppState {
        overlays_popover_open: true,
        ..AppState::default()
    };
    let rt = make_runtime(s, size::WINDOW_DEFAULT);
    let inspector = find_rect(&rt, "develop-inspector");
    assert!(
        (inspector[2] - size::INSPECTOR_W).abs() < 1.0,
        "inspector width must match Studio Airy 388pt, got {:?}",
        inspector
    );
    let popover = find_rect(&rt, "overlays-popover-card");
    assert!(
        popover[1] >= size::TITLEBAR_H,
        "overlays popover must open below titlebar, got {popover:?}"
    );
    assert!(popover[2] > 200.0 && popover[3] > 120.0);

    // 2. Floating hover `ⓘ` info popover anchors cleanly beside its mounted badge in Darkroom & Settings
    let assert_anchored_popover = |card: [f32; 4], badge: [f32; 4], min_x: f32| {
        assert!(card[2] > 180.0 && card[3] > 60.0, "popover size: {card:?}");
        assert!(
            card[0] >= min_x && card[0] + card[2] <= size::WINDOW_DEFAULT.0,
            "popover x bounds: {card:?} (min_x={min_x})"
        );
        assert!(
            card[1] >= size::TITLEBAR_H
                && card[1] + card[3] <= size::WINDOW_DEFAULT.1 - size::STATUS_BAR_H,
            "popover y bounds: {card:?}"
        );
        let beside = card[0] + card[2] <= badge[0] + 1.0 || card[0] >= badge[0] + badge[2] - 1.0;
        assert!(
            beside,
            "popover {card:?} must anchor beside badge {badge:?}"
        );
    };

    let dark_tip = crate::state::InfoTip {
        title: "Exposure & Tone",
        shortcut: Some("Q / W / A / S"),
        description: "Scene-referred EV exposure and tonal recovery.",
        cli_key: "exposure  ·  contrast  ·  highlights  ·  shadows",
        tier: "Tier 0 · Tone",
    };
    let mut s_dark = AppState::default();
    s_dark.set_hovered_info(dark_tip);
    let rt_dark = make_runtime(s_dark, size::WINDOW_DEFAULT);
    let badge_dark = find_rect(&rt_dark, "info-badge-Exposure & Tone");
    let card_dark = find_rect(&rt_dark, "floating-info-popover");
    assert_anchored_popover(card_dark, badge_dark, 0.0);

    let mcp_tip = crate::state::InfoTip {
        title: "Local MCP Server (2025-11-25)",
        shortcut: Some("⌘,"),
        description: "Exposes Rune Darkroom over Streamable HTTP on 127.0.0.1.",
        cli_key: "rd mcp --http --port 37420  ·  127.0.0.1 loopback only",
        tier: "Settings · MCP",
    };
    let mut s_set = AppState::default();
    scene_settings(&mut s_set);
    s_set.set_hovered_info(mcp_tip);
    let rt_set = make_runtime(s_set, size::WINDOW_DEFAULT);
    let badge_set = find_rect(&rt_set, "info-badge-Local MCP Server (2025-11-25)");
    let card_set = find_rect(&rt_set, "floating-info-popover");
    assert_anchored_popover(card_set, badge_set, size::SETTINGS_SIDEBAR_W);
}

#[test]
fn camera_profiles_scene_layout_and_tx_sync() {
    let mut s = AppState::default();
    scene_camera_profiles(&mut s);
    let mut rt = make_runtime(s, size::WINDOW_DEFAULT);

    let inspector = find_rect(&rt, "develop-inspector");
    let vp = find_rect(&rt, "inspector-scroll");
    let selector = find_rect(&rt, "camera-profile-selector");
    let strength = find_rect(&rt, "slider-profile-strength");
    let picker = find_rect(&rt, "camera-profile-picker");
    let cal_group = find_rect(&rt, "profile-group-calibration");
    let sim_group = find_rect(&rt, "profile-group-film-simulations");
    let user_group = find_rect(&rt, "profile-group-user");
    let import_btn = find_rect(&rt, "import-camera-profile-btn");
    let pro_std_btn = find_rect(&rt, "profile-opt-pro_standard");

    // All Camera Profile controls sit inside the right inspector, strictly below titlebar
    // (zero overlap on macOS traffic lights) and within the visible viewport.
    for (name, rect) in [
        ("camera-profile-selector", selector),
        ("slider-profile-strength", strength),
        ("camera-profile-picker", picker),
        ("profile-group-calibration", cal_group),
        ("profile-group-film-simulations", sim_group),
        ("profile-group-user", user_group),
        ("import-camera-profile-btn", import_btn),
        ("profile-opt-pro_standard", pro_std_btn),
    ] {
        assert!(
            rect[2] > 40.0 && rect[3] >= 20.0,
            "{name} must have non-zero size, got {rect:?}"
        );
        assert!(
            rect[0] >= inspector[0] - 0.5 && rect[0] + rect[2] <= inspector[0] + inspector[2] + 0.5,
            "{name} ({rect:?}) must stay within inspector horizontal bounds ({inspector:?})"
        );
        assert!(
            rect[1] >= size::TITLEBAR_H,
            "{name} ({rect:?}) must render strictly below titlebar / traffic lights"
        );
    }
    assert!(
        (strength[3] - size::CAPSULE_SLIDER_H).abs() < 1.0,
        "Profile Strength capsule must match Studio Airy 32pt height, got {strength:?}"
    );
    assert!(
        strength[1] + strength[3] <= vp[1] + vp[3] + 1.0,
        "Profile Strength capsule ({strength:?}) must be immediately visible inside viewport ({vp:?})"
    );
    assert!(
        import_btn[1] + import_btn[3] <= vp[1] + vp[3] + 1.0,
        "Import Profile button ({import_btn:?}) must be visible inside viewport ({vp:?})"
    );

    // Clicking `Rune ProStandard` invokes `set_camera_profile_tx`, pushes undo, and syncs MCP snapshot
    let click_x = pro_std_btn[0] + pro_std_btn[2] * 0.5;
    let click_y = pro_std_btn[1] + pro_std_btn[3] * 0.5;
    rt.pointer_move(click_x, click_y);
    rt.pointer_down(click_x, click_y);
    rt.pointer_up(click_x, click_y);
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.state.recipe.camera_profile, "pro_standard");
    assert!(rt.state.history.can_undo());
    assert_eq!(
        rt.state
            .mcp_shared_canvas
            .lock()
            .unwrap()
            .recipe
            .camera_profile,
        "pro_standard"
    );
    assert_eq!(
        rt.state.active_camera_profile_label(),
        ("Rune ProStandard".to_owned(), false)
    );
}

#[test]
fn ai_select_and_settings_ai_models_layout_zero_overlap() {
    // 1. Layers AI Select scene: controls sit cleanly inside inspector below titlebar;
    //    clicking `AI Models…` jumps straight to Settings → AI Models.
    {
        let mut s = AppState::default();
        scene_layers_ai_select(&mut s);
        let mut rt = make_runtime(s, size::WINDOW_DEFAULT);

        let inspector = find_rect(&rt, "develop-inspector");
        for key in [
            "tool-ai-select",
            "ai-select-controls",
            "ai-sel-include",
            "ai-sel-exclude",
            "ai-sel-invert",
            "ai-sel-clear",
            "ai-sel-done",
            "layers-ai-models-link",
        ] {
            let r = find_rect(&rt, key);
            assert!(r[2] > 20.0 && r[3] >= 14.0, "{key} non-zero rect: {r:?}");
            assert!(
                r[0] >= inspector[0] - 0.5 && r[0] + r[2] <= inspector[0] + inspector[2] + 0.5,
                "{key} ({r:?}) must stay within inspector bounds ({inspector:?})"
            );
            assert!(
                r[1] >= size::TITLEBAR_H,
                "{key} ({r:?}) must clear titlebar / traffic lights"
            );
        }

        let hud = find_rect(&rt, "hud-ai-select");
        let guides = find_rect(&rt, "canvas-vector-guides");
        assert!(hud[1] >= size::TITLEBAR_H && hud[2] > 120.0);
        assert!(guides[1] >= size::TITLEBAR_H && guides[2] > 200.0 && guides[3] > 200.0);

        // Pressing Esc during AI Select runs `ai_select_done_tx` (clears prompts + returns to Hand)
        rt.update(|s, tx| {
            assert!(handle_key(
                s,
                &KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
                tx,
            ));
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.active_tool, CanvasTool::Hand);
        assert!(rt.state.ai_select_points.is_empty());
        assert!(rt.state.ai_select_bbox.is_none());
        assert!(rt.state.ai_select_target_layer.is_none());

        // Click one-click `AI Models…` link -> jumps straight to Settings → AI Models
        let link = find_rect(&rt, "layers-ai-models-link");
        let lx = link[0] + link[2] * 0.5;
        let ly = link[1] + link[3] * 0.5;
        rt.pointer_move(lx, ly);
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.show_settings);
        assert_eq!(rt.state.settings_section, SettingsSection::AiModels);
    }

    // 2. Settings → AI Models scene: all 4 model cards + engine selector + footer render
    //    with zero overlap on macOS traffic lights or left sidebar, and scroll cleanly at WINDOW_MIN.
    {
        let mut s = AppState::default();
        scene_settings_ai_models(&mut s);
        let rt = make_runtime(s, size::WINDOW_DEFAULT);

        let sidebar = find_rect(&rt, "settings-sidebar");
        assert!(sidebar[1] >= size::TITLEBAR_H);
        for key in [
            "settings-ai-engine-card",
            "settings-ai-engine-pills",
            "settings-ai-model-apple-vision",
            "settings-ai-model-sam21",
            "settings-ai-model-sam3-q4f16",
            "settings-ai-model-sam3-fp16",
            "settings-ai-footer-card",
        ] {
            let r = find_rect(&rt, key);
            assert!(r[2] > 200.0 && r[3] >= 24.0, "{key} non-zero rect: {r:?}");
            assert!(
                r[1] >= size::TITLEBAR_H,
                "{key} ({r:?}) must clear titlebar / traffic lights"
            );
            assert!(
                r[0] >= sidebar[0] + sidebar[2] - 0.5,
                "{key} ({r:?}) must not overlap settings sidebar ({sidebar:?})"
            );
        }
    }
}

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
