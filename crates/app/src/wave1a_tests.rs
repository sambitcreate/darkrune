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
        s.user_styles.push(rune_editor_core::UserStyle {
            name: format!("Extra Look {extra:02}"),
            description: "Synthetic test style".to_owned(),
            groups: Vec::new(),
            patch: rune_editor_core::RecipePatch::default(),
        });
        extra += 1;
    }
    s.user_styles.push(rune_editor_core::UserStyle {
        name: "zzclamp First".to_owned(),
        description: "First clamp probe".to_owned(),
        groups: Vec::new(),
        patch: rune_editor_core::RecipePatch {
            exposure: Some(rune_editor_core::ScalarOp::Set(0.5)),
            ..Default::default()
        },
    });
    s.user_styles.push(rune_editor_core::UserStyle {
        name: "zzclamp Second".to_owned(),
        description: "Second clamp probe".to_owned(),
        groups: Vec::new(),
        patch: rune_editor_core::RecipePatch {
            exposure: Some(rune_editor_core::ScalarOp::Set(-0.5)),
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

    // 3. Blocked while recording a shortcut
    rt.update(|s, tx| {
        s.confirm_close = false;
        s.recording_shortcut = Some(ShortcutAction::Brush);
        assert!(!handle_key(s, &cmd_k_command, tx));
    });
    assert!(!rt.state.command_palette.open);

    // 4. Opens normally once blocking dialogs & shortcut recording are cleared
    rt.update(|s, tx| {
        s.recording_shortcut = None;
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

    // Inspector resize clamps cleanly to [INSPECTOR_MIN_W, INSPECTOR_MAX_W]
    s.start_inspector_resize();
    s.drag_inspector_resize(-400.0); // drag far left -> widen to max
    assert_eq!(s.inspector_w, size::INSPECTOR_MAX_W);
    s.drag_inspector_resize(400.0); // drag far right -> shrink to min
    assert_eq!(s.inspector_w, size::INSPECTOR_MIN_W);
    // Escape / cancel restores start width
    s.cancel_rail_resize();
    assert_eq!(s.inspector_w, size::INSPECTOR_W);
    assert_eq!(s.rail_resize, RailResizeState::Idle);

    // Filmstrip resize clamps cleanly to [FILMSTRIP_MIN_H, FILMSTRIP_MAX_H] and commits on end
    s.start_filmstrip_resize();
    s.drag_filmstrip_resize(-200.0); // drag upward -> grow to max
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_MAX_H);
    s.end_rail_resize();
    assert_eq!(s.rail_resize, RailResizeState::Idle);
    assert_eq!(s.filmstrip_h, size::FILMSTRIP_MAX_H);

    s.start_filmstrip_resize();
    s.drag_filmstrip_resize(500.0); // drag downward -> shrink to min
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
fn on_rest_reclaim_keeps_only_active_plus_minus_two_neighbors() {
    let mut s = AppState::default();
    // Ensure at least 7 catalog entries so indices 0..=6 exist
    while s.catalog.entries.len() < 7 {
        let mut dup = s.catalog.entries[0].clone();
        let n = s.catalog.entries.len();
        dup.path = PathBuf::from(format!("demo/Rest_{n:02}.dng"));
        s.catalog.entries.push(dup);
    }
    s.catalog.active_index = Some(3); // neighbors kept: 1, 2, 3, 4, 5; evicted: 0, 6, foreign
    let img = Arc::new(rune_editor_decode::generate_demo_hdr_scene(16, 16));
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
    assert_eq!(cache.len(), 5);
    assert!(!cache.contains_key(&s.catalog.entries[0].path));
    assert!(!cache.contains_key(&s.catalog.entries[6].path));
    assert!(!cache.contains_key(&PathBuf::from("demo/Foreign.dng")));
    for entry in &s.catalog.entries[1..=5] {
        assert!(cache.contains_key(&entry.path));
    }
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
        context_menu::build_photo_card_menu(&s, 0),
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
