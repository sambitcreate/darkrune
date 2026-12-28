use super::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{ChromeInsets, Env, PopupEntry, Runtime, ScrollBars};

use crate::state::{ActivePickerKind, MAX_VISIBLE_TOASTS, ToastAction, ToastTone};

fn make_runtime(state: AppState, win: (f32, f32)) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, view, win, Env::new(true, 1.0));
    rt.set_system_scroll_bars(ScrollBars::Always);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn find_rect(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element with key {key:?}"))
        .rect
}

#[test]
fn command_palette_fuzzy_filter_and_execution() {
    let mut s = AppState::default();
    let all = command_palette::all_commands(&s);
    assert!(all.len() >= 45, "expected rich command palette catalog");

    // Fuzzy subsequence matching finds Tone Curve, Warm Film, and Classic Chrome cleanly
    let tc = command_palette::filter_commands(&all, "tncrv");
    assert!(
        tc.iter()
            .take(5)
            .any(|&(i, _)| all[i].id == "tool:tone_curve"),
        "fuzzy query `tncrv` must match `tool:tone_curve`"
    );

    let wf = command_palette::filter_commands(&all, "warm film");
    assert_eq!(all[wf[0].0].id, "preset:warm_film");

    let cc = command_palette::filter_commands(&all, "classic chrome");
    assert!(
        cc.iter()
            .take(3)
            .any(|&(i, _)| all[i].id == "profile:classic_chrome"),
        "query `classic chrome` must rank `profile:classic_chrome` near top"
    );

    // Execute tool jump -> switches tab and opens card
    s.open_command_palette();
    assert!(s.command_palette.open);
    assert!(s.execute_command_palette_item("tool:keystone", None));
    assert!(!s.command_palette.open);
    assert_eq!(s.active_tab, InspectorTab::Crop);
    assert!(s.keystone_open);

    // Execute bundled preset -> updates recipe with undo
    assert!(s.execute_command_palette_item("preset:warm_film", None));
    assert_eq!(s.recipe.preset_name.as_deref(), Some("Warm Film"));
    assert!(s.history.can_undo());

    // Execute camera profile -> updates camera_profile
    assert!(s.execute_command_palette_item("profile:classic_chrome", None));
    assert_eq!(s.recipe.camera_profile, "classic_chrome");

    // Execute workspace layout reset
    s.inspector_w = 500.0;
    s.filmstrip_h = 220.0;
    assert!(s.execute_command_palette_item("action:reset_layout", None));
    assert_eq!(s.inspector_w, size::INSPECTOR_W);
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_H);

    // Modal dialog renders cleanly inside DialogSize::Large bounds
    s.open_command_palette();
    s.command_palette.query_edit = rune::TextEdit::new("curve");
    let rt = make_runtime(s, size::WINDOW_DEFAULT);
    let dlg = find_rect(&rt, "command-palette-dialog");
    assert!((dlg[2] - DialogSize::Large.width(size::WINDOW_DEFAULT.0)).abs() < 1.0);
    assert!((dlg[3] - DialogSize::Large.height(size::WINDOW_DEFAULT.1)).abs() < 1.0);
}

#[test]
fn command_palette_live_query_typing_and_paste_have_zero_lag() {
    let mut rt = make_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.update(|s, tx| s.open_command_palette_tx(tx));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.command_palette.open);

    // Move selection away from 0, then type a single character:
    // query_edit.text must update immediately (no 1-keystroke lag) and selected must reset to 0.
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.selected, 1);

    rt.key(KeyEvent {
        key: Key::Text("k".into()),
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.query_edit.text, "k");
    assert_eq!(rt.state.command_palette.selected, 0);

    // Count rendered cmd-row-* items: must match live filter for "k" immediately (not unfiltered!)
    let all = command_palette::all_commands(&rt.state);
    let expected_k = command_palette::filter_commands(&all, "k")
        .len()
        .min(command_palette::MAX_VISIBLE_RESULTS);
    let rendered_k = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("cmd-row-")))
        .count();
    assert_eq!(rendered_k, expected_k);
    assert!(
        rendered_k < all.len().min(command_palette::MAX_VISIBLE_RESULTS),
        "single-keystroke filter must narrow results immediately without 1-keystroke lag"
    );

    // Paste into focused search field: must immediately update query_edit.text, filter, and reset selection
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.selected, 1);

    rt.paste("eystone");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.query_edit.text, "keystone");
    assert_eq!(rt.state.command_palette.selected, 0);

    let expected_ks = command_palette::filter_commands(&all, "keystone")
        .len()
        .min(command_palette::MAX_VISIBLE_RESULTS);
    let rendered_ks = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("cmd-row-")))
        .count();
    assert_eq!(rendered_ks, expected_ks);
    assert!(rendered_ks >= 1);

    // Pressing Enter immediately runs the top live-filtered result ("tool:keystone")
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.command_palette.open);
    assert_eq!(rt.state.active_tab, InspectorTab::Crop);
    assert!(rt.state.keystone_open);
}

#[test]
fn command_palette_navigation_and_enter_clamp_to_max_visible_results() {
    let mut s = AppState::default();
    // Ensure catalog strictly exceeds MAX_VISIBLE_RESULTS (60)
    let mut extra = 0usize;
    while command_palette::all_commands(&s).len() <= command_palette::MAX_VISIBLE_RESULTS + 12 {
        s.user_styles.push(darkrune_core::UserStyle {
            schema_version: darkrune_core::RECIPE_SCHEMA_VERSION,
            name: format!("Extra Look {extra:02}"),
            description: "Synthetic test style".to_owned(),
            groups: Vec::new(),
            patch: darkrune_core::RecipePatch::default(),
        });
        extra += 1;
    }
    s.user_styles.push(darkrune_core::UserStyle {
        schema_version: darkrune_core::RECIPE_SCHEMA_VERSION,
        name: "zzclamp First".to_owned(),
        description: "First clamp probe".to_owned(),
        groups: Vec::new(),
        patch: darkrune_core::RecipePatch {
            exposure: Some(darkrune_core::ScalarOp::Set(0.5)),
            ..Default::default()
        },
    });
    s.user_styles.push(darkrune_core::UserStyle {
        schema_version: darkrune_core::RECIPE_SCHEMA_VERSION,
        name: "zzclamp Second".to_owned(),
        description: "Second clamp probe".to_owned(),
        groups: Vec::new(),
        patch: darkrune_core::RecipePatch {
            exposure: Some(darkrune_core::ScalarOp::Set(-0.5)),
            ..Default::default()
        },
    });
    let total = command_palette::all_commands(&s).len();
    assert!(total > command_palette::MAX_VISIBLE_RESULTS);

    let mut rt = make_runtime(s, size::WINDOW_DEFAULT);
    rt.update(|s, tx| s.open_command_palette_tx(tx));
    rt.frame(1.0 / 60.0);

    // Up from row 0 wraps to MAX_VISIBLE_RESULTS - 1 (59), never to invisible row 60+
    rt.key(KeyEvent {
        key: Key::Up,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.command_palette.selected,
        command_palette::MAX_VISIBLE_RESULTS - 1
    );

    // Down from MAX_VISIBLE_RESULTS - 1 wraps back to 0
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.selected, 0);

    // When results shrink below stale `selected`, Up/Down/Enter clamp to visible_len - 1
    rt.update(|s, _| {
        s.command_palette.query_edit = rune::TextEdit::new("zzclamp");
        s.command_palette.selected = 50;
    });
    rt.frame(1.0 / 60.0);
    let all = command_palette::all_commands(&rt.state);
    let clamp_matches = command_palette::filter_commands(&all, "zzclamp");
    assert_eq!(clamp_matches.len(), 2);

    // Up from out-of-bounds 50 clamps to 1 first, then steps to 0
    rt.key(KeyEvent {
        key: Key::Up,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.selected, 0);

    // Reset selected out-of-bounds again, then Down clamps to 1 and wraps cleanly to 0
    rt.update(|s, _| {
        s.command_palette.selected = 55;
    });
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.selected, 0);

    // Reset selected out-of-bounds again, then Enter must execute the clamped highlighted row (index 1 -> "zzclamp Second")
    rt.update(|s, _| {
        s.command_palette.selected = 55;
    });
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.command_palette.open);
    assert!(
        (rt.state.recipe.exposure - (-0.5)).abs() < 1e-4,
        "Enter with stale out-of-bounds selected must execute clamped last visible item (exposure -0.5), got {}",
        rt.state.recipe.exposure
    );
}

#[test]
fn command_palette_modal_precedence_and_cmd_k_toggle_close() {
    let cmd_k_command = KeyEvent {
        key: Key::Command('k'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    };
    let ctrl_k_text = KeyEvent {
        key: Key::Text("k".into()),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    };

    // 1. Blocked while About dialog is open
    let mut rt = make_runtime(
        AppState {
            show_about: true,
            ..AppState::default()
        },
        size::WINDOW_DEFAULT,
    );
    rt.update(|s, tx| {
        assert!(!handle_key(s, &cmd_k_command, tx));
        assert!(!handle_key(s, &ctrl_k_text, tx));
    });
    assert!(!rt.state.command_palette.open);

    // 2. Blocked while Confirm Close dialog is open
    rt.update(|s, tx| {
        s.show_about = false;
        s.confirm_close = true;
        assert!(!handle_key(s, &cmd_k_command, tx));
        assert!(!handle_key(s, &ctrl_k_text, tx));
    });
    assert!(!rt.state.command_palette.open);

    // 3. Blocked while recording a shortcut (consumed with recording error instead of opening palette)
    rt.update(|s, tx| {
        s.confirm_close = false;
        s.recording_shortcut = Some(ShortcutAction::Brush);
        assert!(handle_key(s, &cmd_k_command, tx));
        assert!(s.recording_shortcut_error.is_some());
    });
    assert!(!rt.state.command_palette.open);

    // 4. Opens normally once blocking dialogs & shortcut recording are cleared
    rt.update(|s, tx| {
        s.recording_shortcut = None;
        s.recording_shortcut_error = None;
        assert!(handle_key(s, &cmd_k_command, tx));
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.command_palette.open);

    // 5. While open and search input is focused, pressing ⌘K toggles palette closed cleanly
    rt.key(cmd_k_command.clone());
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.command_palette.open,
        "⌘K must toggle Command Palette closed even while search input is focused"
    );

    // 6. Re-open, type query, then Ctrl+K toggles closed cleanly (not eaten by editor kill-line)
    rt.update(|s, tx| s.open_command_palette_tx(tx));
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.command_palette.query_edit.text, "a");

    rt.key(ctrl_k_text);
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.command_palette.open,
        "Ctrl+K must toggle Command Palette closed even while search input is focused"
    );
}

#[test]
fn command_palette_canvas_actions_and_tools_exit_non_canvas_modes() {
    for cmd_id in [
        "tool:tone_curve",
        "tool:ai_select",
        "action:toggle_compare",
        "action:toggle_clipping",
        "action:toggle_focus_mask",
        "action:toggle_loupe",
        "action:ai_select_tool",
        "action:ai_subject",
        "action:ai_background",
        "action:toggle_compare_variant",
    ] {
        let mut s = AppState {
            show_settings: true,
            show_export: true,
            show_grid_browser: true,
            ..AppState::default()
        };
        s.open_command_palette();
        assert!(
            s.execute_command_palette_item(cmd_id, None),
            "expected command `{cmd_id}` to execute"
        );
        assert!(
            !s.show_settings && !s.show_export && !s.show_grid_browser,
            "command `{cmd_id}` must exit settings, export, and grid browser modes"
        );
    }
}

#[test]
fn toast_queue_bounds_dismiss_expiration_and_render() {
    let mut s = AppState::default();
    let mut ids = Vec::new();
    for i in 0..(MAX_VISIBLE_TOASTS + 2) {
        ids.push(s.push_toast(
            format!("Toast {i}"),
            Some(format!("Detail {i}")),
            if i % 2 == 0 {
                ToastTone::Success
            } else {
                ToastTone::Error
            },
            Some(("Undo".to_owned(), ToastAction::Undo)),
        ));
    }
    assert_eq!(s.toasts.len(), MAX_VISIBLE_TOASTS);
    // Oldest toasts evicted first
    assert!(!s.toasts.iter().any(|t| t.id == ids[0]));
    assert!(s.toasts.iter().any(|t| t.id == *ids.last().unwrap()));

    // Dismiss by id works
    let target_id = s.toasts[0].id;
    assert!(s.dismiss_toast(target_id));
    assert_eq!(s.toasts.len(), MAX_VISIBLE_TOASTS - 1);

    // Expiration prunes info/success at 6s while keeping error until 8.5s
    let future_6s = Instant::now() + Duration::from_secs(6);
    assert!(s.prune_expired_toasts_at(future_6s));
    assert!(s.toasts.iter().all(|t| t.tone == ToastTone::Error));

    let future_10s = Instant::now() + Duration::from_secs(10);
    assert!(s.prune_expired_toasts_at(future_10s));
    assert!(s.toasts.is_empty());

    // Renders bottom-right cleanly above status bar
    s.push_toast(
        "Exported portrait.jpg",
        Some("JPEG (92%)".to_owned()),
        ToastTone::Success,
        Some((
            "Reveal in Finder".to_owned(),
            ToastAction::RevealPath(PathBuf::from("/tmp/portrait.jpg")),
        )),
    );
    let rt = make_runtime(s, size::WINDOW_DEFAULT);
    let stack = find_rect(&rt, "toast-stack");
    assert!(stack[1] + stack[3] <= size::WINDOW_DEFAULT.1 - size::STATUS_BAR_H);
}

#[test]
fn rail_resize_clamps_and_cancels_cleanly() {
    let mut s = AppState::default();
    assert_eq!(s.inspector_w, size::INSPECTOR_W);
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_H);
    s.start_inspector_resize();
    s.drag_inspector_resize(400.0); // Left dock (default): right widens
    assert_eq!(s.inspector_w, size::INSPECTOR_MAX_W);
    s.drag_inspector_resize(-400.0); // Left dock: left shrinks
    assert_eq!(s.inspector_w, size::INSPECTOR_MIN_W);
    s.cancel_rail_resize();
    assert_eq!(s.inspector_w, size::INSPECTOR_W);
    assert_eq!(s.rail_resize, RailResizeState::Idle);
    s.workspace.config.inspector_side = InspectorSide::Right;
    s.start_inspector_resize();
    s.drag_inspector_resize(-400.0); // Right dock: left widens
    assert_eq!(s.inspector_w, size::INSPECTOR_MAX_W);
    s.drag_inspector_resize(400.0); // Right dock: right shrinks
    assert_eq!(s.inspector_w, size::INSPECTOR_MIN_W);
    s.cancel_rail_resize();
    assert_eq!(s.inspector_w, size::INSPECTOR_W);
    s.start_filmstrip_resize();
    s.drag_filmstrip_resize(-200.0);
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_MAX_H);
    s.end_rail_resize();
    s.start_filmstrip_resize();
    s.drag_filmstrip_resize(500.0);
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_MIN_H);
    s.cancel_rail_resize();
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_MAX_H);
}

#[test]
fn active_picker_kind_and_clear_all_pickers_are_mutually_exclusive() {
    let mut s = AppState::default();
    assert_eq!(s.active_picker_kind(), None);

    s.wb_eyedropper_active = true;
    assert_eq!(s.active_picker_kind(), Some(ActivePickerKind::WhiteBalance));

    s.clear_all_pickers();
    assert_eq!(s.active_picker_kind(), None);

    s.film_base_picker_active = true;
    s.color_slice_picker_active = true;
    s.skin_picker_active = true;
    s.readout_picker_active = true;
    s.smart.levels_picker = Some(true);
    s.normalize.picker = Some(crate::normalize_ui::NormalizePick::Source);
    s.pickers.armed = Some(crate::pickers_ui::PickTarget::CurvePoint);
    s.clear_all_pickers();
    assert_eq!(s.active_picker_kind(), None);
    assert!(!s.wb_eyedropper_active);
    assert!(!s.film_base_picker_active);
    assert!(!s.color_slice_picker_active);
    assert!(!s.skin_picker_active);
    assert!(!s.readout_picker_active);
    assert!(s.smart.levels_picker.is_none());
    assert!(s.normalize.picker.is_none());
    assert!(s.pickers.armed.is_none());
}

#[test]
fn on_rest_reclaim_keeps_only_active_plus_minus_one_neighbors() {
    let mut s = AppState::default();
    // Ensure at least 7 catalog entries so indices 0..=6 exist
    while s.catalog.entries.len() < 7 {
        let mut dup = s.catalog.entries[0].clone();
        let n = s.catalog.entries.len();
        dup.path = PathBuf::from(format!("demo/Rest_{n:02}.dng"));
        s.catalog.entries.push(dup);
    }
    s.catalog.active_index = Some(3); // active ± 1 neighbors kept: 2, 4 (bounded by MAX_PREFETCH_CACHE_ENTRIES = 2)
    let img = Arc::new(darkrune_decode::generate_demo_hdr_scene(16, 16));
    {
        let mut cache = s.prefetch_cache.lock().unwrap();
        cache.clear();
        for entry in &s.catalog.entries {
            cache.insert(entry.path.clone(), Arc::clone(&img));
        }
        cache.insert(PathBuf::from("demo/Foreign.dng"), Arc::clone(&img));
    }

    let ui_changed = s.on_rest_reclaim();
    assert!(!ui_changed);
    let cache = s.prefetch_cache.lock().unwrap();
    assert_eq!(cache.len(), crate::state::MAX_PREFETCH_CACHE_ENTRIES);
    for evicted in [0, 1, 3, 5, 6] {
        assert!(!cache.contains_key(&s.catalog.entries[evicted].path));
    }
    assert!(!cache.contains_key(&PathBuf::from("demo/Foreign.dng")));
    assert!(cache.contains_key(&s.catalog.entries[2].path));
    assert!(cache.contains_key(&s.catalog.entries[4].path));
}

#[test]
fn pointer_move_over_canvas_only_bumps_cursor_rev_and_keeps_chrome_cached() {
    let mut s = AppState {
        viewport_rect_pts: [800.0, 600.0],
        viewport_scale: 1.0,
        ..AppState::default()
    };
    let insets = ChromeInsets::default();
    let tb_before = s.toolbar_region_key(insets);
    let fs_before = s.filmstrip_region_key();
    let st_before = s.status_region_key();
    let ctrl_before = s.inspector_controls_region_key();
    let cur_before = s.ui_cursor_rev;

    assert!(s.update_cursor_readout_changed(400.0, 300.0));
    assert!(s.ui_cursor_rev > cur_before);
    assert_eq!(s.toolbar_region_key(insets), tb_before);
    assert_eq!(s.filmstrip_region_key(), fs_before);
    assert_eq!(s.status_region_key(), st_before);
    assert_eq!(s.inspector_controls_region_key(), ctrl_before);

    // Moving loupe UV alone also leaves toolbar, filmstrip, status & controls untouched
    s.camera.loupe_enabled = true;
    let tb_with_loupe = s.toolbar_region_key(insets);
    assert!(s.update_loupe_uv_changed(420.0, 310.0));
    assert_eq!(s.toolbar_region_key(insets), tb_with_loupe);
    assert_eq!(s.filmstrip_region_key(), fs_before);
    assert_eq!(s.status_region_key(), st_before);
    assert_eq!(s.inspector_controls_region_key(), ctrl_before);
}

#[test]
fn context_menus_and_modal_dialogs_are_well_formed() {
    let mut s = AppState::default();
    s.add_layer_with_shape("Sky".to_owned(), Some(MaskShape::Filled));

    for menu in [
        context_menu::build_canvas_menu(&s),
        context_menu::build_photo_context_menu(&s, 0),
        context_menu::build_layer_row_menu(&s, 0),
        context_menu::build_add_layer_menu(&s),
    ] {
        assert!(!menu.entries().is_empty());
        let mut ids = std::collections::HashSet::new();
        fn collect_ids(entries: &[PopupEntry], ids: &mut std::collections::HashSet<String>) {
            for e in entries {
                match e {
                    PopupEntry::Item(it) => {
                        assert!(!it.id().is_empty());
                        assert!(ids.insert(it.id().to_owned()), "duplicate id {}", it.id());
                    }
                    PopupEntry::Submenu { menu, .. } => collect_ids(menu.entries(), ids),
                    _ => {}
                }
            }
        }
        collect_ids(menu.entries(), &mut ids);
    }

    // About & Close Confirm modal dialogs clamp cleanly via DialogSize::Normal
    s.show_about = true;
    let rt_about = make_runtime(s, size::WINDOW_MIN);
    let about = find_rect(&rt_about, "about-card");
    assert!((about[2] - DialogSize::Normal.width(size::WINDOW_MIN.0)).abs() < 1.0);

    let s_close = AppState {
        confirm_close: true,
        ..AppState::default()
    };
    let rt_close = make_runtime(s_close, size::WINDOW_MIN);
    let close = find_rect(&rt_close, "close-confirm-card");
    assert!((close[2] - DialogSize::Normal.width(size::WINDOW_MIN.0)).abs() < 1.0);
}

#[test]
fn region_keys_track_metadata_albums_masks_normalize_clipboard_curve_hover_and_pins() {
    let mut s = AppState {
        active_tab: InspectorTab::Metadata,
        ..AppState::default()
    };

    // 1. Metadata typing, cursor/anchor movement, keywords, xmp & status
    let k0 = s.inspector_controls_region_key();
    s.meta_editor.fields[0].text = "Portrait".to_owned();
    let k1 = s.inspector_controls_region_key();
    assert_ne!(k0, k1, "typing in IPTC field must invalidate controls key");
    s.meta_editor.fields[0].anchor = 2;
    s.meta_editor.fields[0].focus = 5;
    let k2 = s.inspector_controls_region_key();
    assert_ne!(k1, k2, "caret/selection move must invalidate controls key");
    s.meta_editor.keywords.push("studio".to_owned());
    let k3 = s.inspector_controls_region_key();
    assert_ne!(k2, k3);
    s.meta_editor.write_xmp = true;
    assert_ne!(k3, s.inspector_controls_region_key());

    // 2. Smart Albums, facets & album_filter (both inspector and filmstrip)
    let a0 = s.inspector_controls_region_key();
    s.albums.albums.push(darkrune_core::albums::SmartAlbum {
        name: "Selects".to_owned(),
        match_mode: darkrune_core::albums::MatchMode::All,
        rules: Vec::new(),
    });
    let a1 = s.inspector_controls_region_key();
    assert_ne!(a0, a1);
    s.albums.facets = Some(darkrune_core::albums::Facets {
        total: 3,
        ..Default::default()
    });
    assert_ne!(a1, s.inspector_controls_region_key());
    let f0 = s.filmstrip_region_key();
    let mut set = std::collections::HashSet::new();
    set.insert(PathBuf::from("a.dng"));
    s.catalog.set_album_filter(Some(("A".to_owned(), set)));
    let f1 = s.filmstrip_region_key();
    assert_ne!(f0, f1);
    let mut set2 = std::collections::HashSet::new();
    set2.insert(PathBuf::from("b.dng"));
    s.catalog.set_album_filter(Some(("B".to_owned(), set2)));
    assert_ne!(
        f1,
        s.filmstrip_region_key(),
        "switching album_filter label must invalidate filmstrip key"
    );
    s.similar.expanded.insert(0);
    let s1 = s.filmstrip_region_key();
    s.similar.expanded.remove(&0);
    s.similar.expanded.insert(1);
    assert_ne!(
        s1,
        s.filmstrip_region_key(),
        "swapping expanded stack indices must invalidate filmstrip key"
    );

    // 3. Magic Brush / Masks UI & Normalize target set/clear
    let m0 = s.inspector_controls_region_key();
    s.masks_ui.magic_contiguous = !s.masks_ui.magic_contiguous;
    let m1 = s.inspector_controls_region_key();
    assert_ne!(m0, m1);
    s.masks_ui.auto_mask = true;
    assert_ne!(m1, s.inspector_controls_region_key());
    let n0 = s.inspector_controls_region_key();
    s.normalize.target = Some([0.4, 0.5, 0.6]);
    let n1 = s.inspector_controls_region_key();
    assert_ne!(n0, n1);
    s.normalize.target = None;
    assert_ne!(n1, s.inspector_controls_region_key());

    // 4. Clipboard copy & clipboard_groups member swap (same len)
    s.active_tab = InspectorTab::Presets;
    let c0 = s.inspector_controls_region_key();
    s.catalog.copy_adjustments(&s.recipe);
    let c1 = s.inspector_controls_region_key();
    assert_ne!(c0, c1, "copy_adjustments must invalidate controls key");
    s.clipboard_groups.clear();
    s.clipboard_groups.insert("wb".to_owned());
    let g1 = s.inspector_controls_region_key();
    s.clipboard_groups.clear();
    s.clipboard_groups.insert("tone".to_owned());
    assert_ne!(g1, s.inspector_controls_region_key());

    // 5. Tone Curve live hover & hovered_info badge highlight
    s.active_tab = InspectorTab::Light;
    s.curve_open = true;
    let h0 = s.inspector_controls_region_key();
    s.cursor_readout = Some(CursorColorReadout {
        rgb8: [120, 140, 160],
        hsl: [210.0, 20.0, 55.0],
        lab: [58.0, -3.0, -12.0],
    });
    assert_ne!(
        h0,
        s.inspector_controls_region_key(),
        "open Tone Curve must react to cursor_readout hover"
    );
    let tip = crate::state::InfoTip {
        title: "Tone Curve",
        shortcut: None,
        description: "Parametric curve.",
        cli_key: "curves",
        tier: "Tier 0",
    };
    let i0 = s.inspector_controls_region_key();
    let r0 = s.inspector_region_key();
    s.begin_hover_intent(tip, Instant::now());
    assert_ne!(i0, s.inspector_controls_region_key());
    assert_ne!(r0, s.inspector_region_key());

    // 6. Pinned readout cap-4 eviction refreshes inspector_region_key
    s.pinned_readouts = (0..crate::state::MAX_PINNED_READOUTS)
        .map(|i| PinnedReadout {
            source_uv: [0.1 * i as f32, 0.2],
            slot_uv: [0.1 * i as f32, 0.2],
        })
        .collect();
    let p0 = s.inspector_region_key();
    s.pinned_readouts.remove(0);
    s.pinned_readouts.push(PinnedReadout {
        source_uv: [0.85, 0.75],
        slot_uv: [0.85, 0.75],
    });
    assert_ne!(p0, s.inspector_region_key());
}

#[test]
fn toast_expiry_delay_picker_exclusion_hover_dismiss_and_resize_cancel() {
    // 1. next_toast_expiry_delay reports shortest remaining TTL and ZERO when expired
    let mut s = AppState::default();
    let t0 = Instant::now();
    assert_eq!(s.next_toast_expiry_delay(t0), None);
    s.push_toast("Err", None, ToastTone::Error, None);
    s.push_toast("Ok", None, ToastTone::Success, None);
    let d0 = s.next_toast_expiry_delay(t0).unwrap();
    assert!(d0 <= Duration::from_millis(5500) && d0 > Duration::from_secs(4));
    assert_eq!(
        s.next_toast_expiry_delay(t0 + Duration::from_secs(6)),
        Some(Duration::ZERO)
    );
    assert!(s.prune_expired_toasts_at(t0 + Duration::from_secs(6)));
    let d1 = s
        .next_toast_expiry_delay(t0 + Duration::from_secs(6))
        .unwrap();
    assert!(d1 > Duration::from_secs(1) && d1 <= Duration::from_millis(2600));

    // 2. toggle_levels_picker_tx clears normalize.picker and set_active_tab clears all pickers
    let mut rt = make_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.update(|st, tx| {
        st.normalize.picker = Some(crate::normalize_ui::NormalizePick::Source);
        st.toggle_levels_picker_tx(true, tx);
        assert!(st.normalize.picker.is_none());
        assert_eq!(st.smart.levels_picker, Some(true));
        st.toggle_normalize_picker_tx(crate::normalize_ui::NormalizePick::Target, tx);
        assert!(st.smart.levels_picker.is_none());
        assert_eq!(
            st.normalize.picker,
            Some(crate::normalize_ui::NormalizePick::Target)
        );
        st.set_active_tab(InspectorTab::Detail);
        assert_eq!(st.active_picker_kind(), None);
    });

    // 3. dismiss_hovered_info clears hovered_info + hover_intent and bumps ui_inspector_rev
    let tip = crate::state::InfoTip {
        title: "Levels",
        shortcut: None,
        description: "Black/white point.",
        cli_key: "levels",
        tier: "Tier 0",
    };
    let mut s2 = AppState::default();
    let rev0 = s2.ui_inspector_rev;
    s2.begin_hover_intent(tip, Instant::now());
    s2.set_active_tab(InspectorTab::Color);
    assert!(s2.hovered_info.is_none());
    assert!(s2.hover_intent.hovered_info_since.is_none());
    assert!(!s2.hover_intent.hover_info_ready);
    assert!(s2.ui_inspector_rev > rev0);

    // 4. clear_transient_interactions cancels active rail resize and restores start dimension
    s2.start_inspector_resize();
    s2.drag_inspector_resize(-120.0);
    assert_ne!(s2.inspector_w, size::INSPECTOR_W);
    s2.clear_transient_interactions();
    assert_eq!(s2.inspector_w, size::INSPECTOR_W);
    assert_eq!(s2.rail_resize, RailResizeState::Idle);
    s2.start_filmstrip_resize();
    s2.drag_filmstrip_resize(-80.0);
    assert_ne!(s2.filmstrip_h, size::FILMSTRIP_H);
    s2.clear_transient_interactions();
    assert_eq!(s2.filmstrip_h, size::FILMSTRIP_H);
    assert_eq!(s2.rail_resize, RailResizeState::Idle);
}
