use super::scroll_tests::find_rect;
use super::*;
use darkrune_core::{
    BuiltInTabId, CustomButtonAction, CustomButtonSpec, CustomPanelItem, InspectorSide, ToolCardId,
    ToolbarItemId, WorkspaceIconId, WorkspaceLayoutConfig,
};
use rune::{ChromeInsets, Env, Runtime, ScrollBars};

use crate::state::PersistedAppSettings;
use crate::workspace_state::{ActiveInspectorPanel, WorkspaceDragTarget};

fn make_ws_runtime(state: AppState, win: (f32, f32)) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, view, win, Env::new(true, 1.0));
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

fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] - 0.5
        && a[0] + a[2] > b[0] + 0.5
        && a[1] < b[1] + b[3] - 0.5
        && a[1] + a[3] > b[1] + 0.5
}

fn assert_no_traffic_light_overlap(rt: &Runtime<AppState>, label: &str) {
    let traffic_cluster = [16.0_f32, 17.0, 54.0, 14.0];
    let left = find_rect(rt, "toolbar-left");
    assert!(
        left[0] >= 78.0 && !rects_overlap(left, traffic_cluster),
        "{label}: toolbar-left ({left:?}) overlaps traffic lights"
    );
    let center = find_rect(rt, "toolbar-center");
    let right = find_rect(rt, "toolbar-right");
    assert!(
        !rects_overlap(left, center) && !rects_overlap(center, right),
        "{label}: toolbar clusters overlap: left={left:?} center={center:?} right={right:?}"
    );
}

#[test]
fn workspace_defaults_left_and_switches_to_right() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    assert_eq!(
        rt.state.workspace.config.inspector_side,
        InspectorSide::Left
    );
    let insp_l = find_rect(&rt, "develop-inspector");
    let stage_l = find_rect(&rt, "stage-column");
    assert!(insp_l[0] < 1.0);
    assert!(stage_l[0] >= insp_l[0] + insp_l[2] - 1.0);

    rt.update(|s, tx| s.set_inspector_side_tx(InspectorSide::Right, tx));
    for _ in 0..45 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.workspace.config.inspector_side,
        InspectorSide::Right
    );
    let insp_r = find_rect(&rt, "develop-inspector");
    let stage_r = find_rect(&rt, "stage-column");
    assert!(
        insp_r[0] + insp_r[2] >= size::WINDOW_DEFAULT.0 - 1.0,
        "insp_r={insp_r:?} stage_r={stage_r:?}"
    );
    assert!(
        stage_r[0] < 1.0 && stage_r[0] + stage_r[2] <= insp_r[0] + 1.0,
        "insp_r={insp_r:?} stage_r={stage_r:?}"
    );
}

#[test]
fn edit_mode_toggle_and_escape_precedence() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    let esc = KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    };

    rt.update(|s, tx| {
        s.camera.crop_mode = true;
        s.toggle_workspace_edit_mode_tx(tx);
        assert!(s.workspace.edit_mode);
        s.workspace.add_toolbar_picker_open = true;
        s.open_new_panel_editor();
        s.start_workspace_drag(WorkspaceDragTarget::ToolbarItem {
            cluster_right: false,
            index: 0,
            id: ToolbarItemId::ZoomControl.item_key(),
        });
        assert!(s.workspace.drag.is_some());

        // 1. Esc cancels active workspace drag first
        assert!(handle_key(s, &esc, tx));
        assert!(s.workspace.drag.is_none());
        assert!(s.workspace.panel_editor.is_some());

        // 2. Next Esc closes panel editor modal
        assert!(handle_key(s, &esc, tx));
        assert!(s.workspace.panel_editor.is_none());

        // 3. Next Esc closes add-toolbar / add-tool pickers
        s.workspace.add_toolbar_picker_open = true;
        assert!(handle_key(s, &esc, tx));
        assert!(!s.workspace.add_toolbar_picker_open);
        assert!(s.workspace.edit_mode);

        // 4. Next Esc exits Edit Mode BEFORE cancelling crop mode
        assert!(handle_key(s, &esc, tx));
        assert!(!s.workspace.edit_mode);
        assert!(s.camera.crop_mode);

        // 5. Final Esc exits crop mode
        assert!(handle_key(s, &esc, tx));
        assert!(!s.camera.crop_mode);
    });
}

#[test]
fn card_reorder_hide_add_and_restore_defaults() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.update(|s, tx| {
        s.set_active_tab(InspectorTab::Light);
        let initial = s.workspace.config.cards_for_tab(BuiltInTabId::Light);
        assert!(initial.len() >= 4);

        // Reorder first two cards
        s.move_active_panel_item_tx(0, 1, tx);
        let moved = s.workspace.config.cards_for_tab(BuiltInTabId::Light);
        assert_eq!(moved[0], initial[1]);
        assert_eq!(moved[1], initial[0]);

        // Hide first card
        let removed_card = moved[0];
        s.remove_active_panel_item_tx(0, tx);
        assert!(
            !s.workspace
                .config
                .cards_for_tab(BuiltInTabId::Light)
                .contains(&removed_card)
        );

        // Add card back (and cross-tab card)
        s.add_tool_to_active_panel_tx(removed_card, tx);
        s.add_tool_to_active_panel_tx(ToolCardId::ColorBalance, tx);
        let with_extra = s.workspace.config.cards_for_tab(BuiltInTabId::Light);
        assert!(with_extra.contains(&removed_card));
        assert!(with_extra.contains(&ToolCardId::ColorBalance));
        assert!(s.workspace.config.is_tab_customized(BuiltInTabId::Light));

        // Restore defaults
        s.restore_active_tab_defaults_tx(tx);
        assert!(!s.workspace.config.is_tab_customized(BuiltInTabId::Light));
        assert_eq!(
            s.workspace.config.cards_for_tab(BuiltInTabId::Light),
            initial
        );
    });
}

#[test]
fn custom_panel_crud_and_mixed_items() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.update(|s, tx| {
        // Create custom panel
        s.open_new_panel_editor();
        s.workspace.panel_name_edit = rune::TextEdit::new("Portrait Retouch");
        if let Some(ed) = s.workspace.panel_editor.as_mut() {
            ed.icon = WorkspaceIconId::Wand;
        }
        s.save_panel_editor_tx(tx);
        assert_eq!(s.workspace.config.custom_panels.len(), 1);
        let panel_id = s.workspace.config.custom_panels[0].id.clone();
        assert_eq!(s.workspace.config.custom_panels[0].name, "Portrait Retouch");
        assert_eq!(
            s.workspace.active_panel,
            ActiveInspectorPanel::Custom(panel_id.clone())
        );

        // Add mixed tools + custom action buttons
        s.add_tool_to_active_panel_tx(ToolCardId::WhiteBalance, tx);
        s.add_action_to_active_panel_tx(CustomButtonAction::AutoTone, tx);
        s.add_tool_to_active_panel_tx(ToolCardId::ExposureTone, tx);
        assert_eq!(s.workspace.config.custom_panels[0].items.len(), 3);
        assert!(matches!(
            s.workspace.config.custom_panels[0].items[1],
            CustomPanelItem::Action { .. }
        ));

        // Reorder items inside custom panel
        s.move_active_panel_item_tx(0, 2, tx);
        assert!(matches!(
            s.workspace.config.custom_panels[0].items[2],
            CustomPanelItem::Tool {
                card: ToolCardId::WhiteBalance
            }
        ));

        // Rename custom panel
        s.open_edit_panel_editor_tx(&panel_id, tx);
        s.workspace.panel_name_edit = rune::TextEdit::new("Studio Portrait");
        if let Some(ed) = s.workspace.panel_editor.as_mut() {
            ed.icon = WorkspaceIconId::Sparkles;
        }
        s.save_panel_editor_tx(tx);
        assert_eq!(s.workspace.config.custom_panels[0].name, "Studio Portrait");
        assert_eq!(
            s.workspace.config.custom_panels[0].icon,
            WorkspaceIconId::Sparkles
        );

        // Delete custom panel falls back cleanly to built-in tab
        s.delete_custom_panel_tx(&panel_id, tx);
        assert!(s.workspace.config.custom_panels.is_empty());
        assert!(matches!(
            s.workspace.active_panel,
            ActiveInspectorPanel::BuiltIn(_)
        ));
    });
}

#[test]
fn toolbar_reorder_hide_add_custom_and_reset() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.update(|s, tx| {
        let orig_center = s.workspace.config.toolbar_center.clone();
        let orig_right = s.workspace.config.toolbar_right.clone();

        // Reorder center
        s.move_toolbar_item_tx(false, 0, 1, tx);
        assert_eq!(s.workspace.config.toolbar_center[0], orig_center[1]);

        // Hide GridBrowser from right
        let grid_idx = s
            .workspace
            .config
            .toolbar_right
            .iter()
            .position(|i| matches!(i, ToolbarItemId::GridBrowser))
            .unwrap();
        s.remove_toolbar_item_tx(true, grid_idx, tx);
        assert!(
            !s.workspace
                .config
                .toolbar_right
                .iter()
                .any(|i| matches!(i, ToolbarItemId::GridBrowser))
        );

        // Add custom preset action to toolbar
        s.add_toolbar_item_tx(
            true,
            ToolbarItemId::CustomAction {
                button: CustomButtonSpec {
                    id: String::new(),
                    label: Some("Warm Film".to_owned()),
                    icon: Some(WorkspaceIconId::Sparkles),
                    action: CustomButtonAction::ApplyPreset {
                        preset_id: "warm_film".to_owned(),
                    },
                },
            },
            tx,
        );
        assert!(s.workspace.config.toolbar_right.iter().any(|i| matches!(
            i,
            ToolbarItemId::CustomAction { button } if !button.id.is_empty()
        )));

        // Reset toolbar restores both clusters
        s.reset_toolbar_tx(tx);
        assert_eq!(s.workspace.config.toolbar_center, orig_center);
        assert_eq!(s.workspace.config.toolbar_right, orig_right);
    });
}

#[test]
fn persisted_settings_workspace_json_roundtrip() {
    let mut s = AppState::default();
    s.workspace.config.inspector_side = InspectorSide::Right;
    s.workspace.config.pin_histogram = false;
    s.workspace.config.custom_panels.push(CustomPanelSpec {
        id: "p-1".to_owned(),
        name: "Color Grade".to_owned(),
        icon: WorkspaceIconId::Palette,
        items: vec![
            CustomPanelItem::Tool {
                card: ToolCardId::ColorBalance,
            },
            CustomPanelItem::Action {
                button: CustomButtonSpec {
                    id: "btn-1".to_owned(),
                    label: Some("Auto WB".to_owned()),
                    icon: Some(WorkspaceIconId::Wand),
                    action: CustomButtonAction::AutoWb,
                },
            },
        ],
    });
    s.workspace
        .config
        .toolbar_right
        .push(ToolbarItemId::CustomAction {
            button: CustomButtonSpec {
                id: "tb-1".to_owned(),
                label: Some("Loupe".to_owned()),
                icon: Some(WorkspaceIconId::Eye),
                action: CustomButtonAction::Loupe,
            },
        });

    let json = s.persisted_settings().to_json_pretty();
    let parsed = PersistedAppSettings::from_json_str(&json, s.mcp_settings.clone());
    assert_eq!(parsed.workspace.inspector_side, InspectorSide::Right);
    assert!(!parsed.workspace.pin_histogram);
    assert_eq!(parsed.workspace.custom_panels.len(), 1);
    assert_eq!(parsed.workspace.custom_panels[0].name, "Color Grade");
    assert_eq!(parsed.workspace.custom_panels[0].items.len(), 2);
    assert!(
        parsed
            .workspace
            .toolbar_right
            .iter()
            .any(|i| matches!(i, ToolbarItemId::CustomAction { button } if button.id == "tb-1"))
    );
}

#[test]
fn workspace_scenes_render_with_zero_overlapping_chrome() {
    // 1. Default editorial (Left dock)
    let mut s_ed = AppState::default();
    scene_editorial(&mut s_ed);
    let rt_ed = make_ws_runtime(s_ed, size::WINDOW_DEFAULT);
    assert_no_traffic_light_overlap(&rt_ed, "editorial");

    // 2. Right dock
    let mut s_r = AppState::default();
    scene_inspector_right(&mut s_r);
    let rt_r = make_ws_runtime(s_r, size::WINDOW_DEFAULT);
    assert_no_traffic_light_overlap(&rt_r, "inspector-right");

    // 3. Edit mode + custom panel + toolbar add button
    let mut s_edit = AppState::default();
    scene_workspace_edit(&mut s_edit);
    let rt_edit = make_ws_runtime(s_edit, size::WINDOW_DEFAULT);
    assert_no_traffic_light_overlap(&rt_edit, "workspace-edit");
    let add_tb = find_rect(&rt_edit, "btn-toolbar-add-item");
    assert!(add_tb[2] > 20.0 && add_tb[3] > 18.0);

    // 4. Settings Appearance shows Inspector Position & Edit Workspace button
    let mut s_set = AppState::default();
    scene_settings_appearance_dark(&mut s_set);
    let rt_set = make_ws_runtime(s_set, size::WINDOW_DEFAULT);
    assert_no_traffic_light_overlap(&rt_set, "settings-appearance-dark");
    let side_seg = find_rect(&rt_set, "settings-seg-inspector-side");
    let edit_btn = find_rect(&rt_set, "settings-btn-edit-workspace");
    assert!(side_seg[2] > 80.0 && edit_btn[2] > 60.0);

    // 5. Command Palette workspace entries execute cleanly
    let mut s_cmd = AppState::default();
    let cmds = command_palette::all_commands(&s_cmd);
    assert!(cmds.iter().any(|c| c.id == "ws:edit_mode"));
    assert!(cmds.iter().any(|c| c.id == "ws:dock_right"));
    assert_eq!(
        cmds.iter()
            .filter(|c| c.title == "Reset Workspace Layout")
            .count(),
        1,
        "Command Palette must not contain duplicate Reset Workspace Layout entries"
    );
    assert!(s_cmd.execute_command_palette_item("ws:dock_right", None));
    assert_eq!(s_cmd.workspace.config.inspector_side, InspectorSide::Right);
    assert!(s_cmd.execute_command_palette_item("ws:edit_mode", None));
    assert!(s_cmd.workspace.edit_mode);
}

#[test]
fn edit_mode_toolbar_and_hud_fit_at_min_window_without_overlap() {
    let mut s = AppState::default();
    scene_workspace_edit(&mut s);
    let rt = make_ws_runtime(s, size::WINDOW_MIN);
    assert_no_traffic_light_overlap(&rt, "workspace-edit-min");

    let add_tb = find_rect(&rt, "btn-toolbar-add-item");
    let right = find_rect(&rt, "toolbar-right");
    assert!(
        add_tb[0] + add_tb[2] <= size::WINDOW_MIN.0 + 0.5
            && right[0] + right[2] <= size::WINDOW_MIN.0 + 0.5,
        "Edit toolbar overflows WINDOW_MIN: add_tb={add_tb:?} right={right:?}"
    );

    let hud = find_rect(&rt, "ws-edit-hud");
    let insp = find_rect(&rt, "develop-inspector");
    assert!(
        hud[0] >= insp[0] + insp[2] - 1.0,
        "Editing HUD ({hud:?}) must center over stage without overlapping Left inspector ({insp:?})"
    );
}

#[test]
fn unequal_size_drag_reorder_is_continuous_and_cancels_cleanly() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.update(|s, tx| {
        s.set_active_tab(InspectorTab::Light);
        let cards = s.workspace.config.cards_for_tab(BuiltInTabId::Light);
        let first_key = format!("tool:{}", cards[0].slug());
        let second_key = format!("tool:{}", cards[1].slug());
        // Simulate unequal heights: 60pt card above a 240pt card with 12pt gap
        s.workspace
            .record_item_rect(&first_key, [0.0, 0.0, 300.0, 60.0]);
        s.workspace
            .record_item_rect(&second_key, [0.0, 72.0, 300.0, 240.0]);

        s.start_workspace_drag(WorkspaceDragTarget::InspectorCard {
            panel: ActiveInspectorPanel::BuiltIn(InspectorTab::Light),
            index: 0,
            id: first_key.clone(),
        });
        // Within 4pt deadzone: does not activate or swap
        s.update_workspace_drag_tx(2.0, tx);
        assert!(!s.workspace.is_dragging_id(&first_key));

        // Drag +170pt past second card's midpoint (192pt): swaps without visual teleport!
        s.update_workspace_drag_tx(170.0, tx);
        assert!(s.workspace.is_dragging_id(&first_key));
        let reordered = s.workspace.config.cards_for_tab(BuiltInTabId::Light);
        assert_eq!(reordered[0], cards[1]);
        assert_eq!(reordered[1], cards[0]);
        // Rendered center = new_mid (282) + visual_delta must equal start_center (30) + 170 = 200
        let vd = s.workspace.drag_visual_delta(&first_key).unwrap();
        assert!((282.0 + vd - 200.0).abs() < 0.5, "teleported: vd={vd}");

        // Cancelling rolls back the config completely
        s.end_workspace_drag_tx(true, tx);
        assert!(s.workspace.drag.is_none());
        assert_eq!(s.workspace.config.cards_for_tab(BuiltInTabId::Light), cards);
    });
}

#[test]
fn reload_id_seeding_prevents_custom_button_id_collisions() {
    let mut cfg = WorkspaceLayoutConfig::default();
    cfg.custom_panels.push(CustomPanelSpec {
        id: "panel-1".to_owned(),
        name: "My Panel".to_owned(),
        icon: WorkspaceIconId::Sparkles,
        items: vec![CustomPanelItem::Action {
            button: CustomButtonSpec {
                id: "panel-act-1".to_owned(),
                label: None,
                icon: None,
                action: CustomButtonAction::AutoTone,
            },
        }],
    });
    cfg.toolbar_right.push(ToolbarItemId::CustomAction {
        button: CustomButtonSpec {
            id: "tb-act-1".to_owned(),
            label: None,
            icon: None,
            action: CustomButtonAction::Loupe,
        },
    });

    let s = AppState {
        workspace: crate::workspace_state::WorkspaceRuntimeState::with_config(cfg),
        ..AppState::default()
    };
    let mut rt = make_ws_runtime(s, size::WINDOW_DEFAULT);
    rt.update(|s, tx| {
        s.select_inspector_panel(ActiveInspectorPanel::Custom("panel-1".to_owned()));
        s.add_action_to_active_panel_tx(CustomButtonAction::AutoWb, tx);
        let items = &s.workspace.config.custom_panels[0].items;
        let ids: std::collections::HashSet<String> = items.iter().map(|i| i.item_key()).collect();
        assert_eq!(ids.len(), 2, "panel action IDs collided: {items:?}");

        s.add_toolbar_item_tx(
            true,
            ToolbarItemId::CustomAction {
                button: CustomButtonSpec {
                    id: String::new(),
                    label: None,
                    icon: None,
                    action: CustomButtonAction::AutoTone,
                },
            },
            tx,
        );
        let tb_keys: std::collections::HashSet<String> = s
            .workspace
            .config
            .toolbar_right
            .iter()
            .map(ToolbarItemId::item_key)
            .collect();
        assert_eq!(tb_keys.len(), s.workspace.config.toolbar_right.len());
    });
}

#[test]
fn shortcuts_json_roundtrip_survives_panel_named_shortcuts() {
    let mut s = AppState::default();
    let _ = s
        .shortcuts
        .set_key(crate::state::ShortcutAction::CompareSplit, "k");
    s.workspace.config.custom_panels.push(CustomPanelSpec {
        id: "p-sc".to_owned(),
        name: "shortcuts".to_owned(),
        icon: WorkspaceIconId::Tag,
        items: vec![],
    });
    let json = s.persisted_settings().to_json_pretty();
    let parsed = PersistedAppSettings::from_json_str(&json, s.mcp_settings.clone());
    assert_eq!(
        parsed
            .shortcuts
            .display_key(crate::state::ShortcutAction::CompareSplit),
        "K"
    );
    assert_eq!(parsed.workspace.custom_panels[0].name, "shortcuts");
}

#[test]
fn pinned_histogram_and_histogram_card_never_duplicate_keys() {
    let mut s = AppState::default();
    s.set_active_tab(InspectorTab::Light);
    s.workspace.config.pin_histogram = true;
    s.workspace
        .config
        .tab_cards
        .insert(BuiltInTabId::Light, vec![ToolCardId::Histogram]);
    let rt = make_ws_runtime(s, size::WINDOW_DEFAULT);
    // Rendering completes cleanly and only one histogram-card exists in the tree
    let hist = find_rect(&rt, "histogram-card");
    assert!(hist[2] > 100.0 && hist[3] > 60.0);
}

#[test]
fn edit_mode_gates_darkroom_shortcuts_and_scrolls_many_custom_panels() {
    let mut s = AppState::default();
    s.set_active_tab(InspectorTab::Light);
    s.workspace.edit_mode = true;
    for i in 0..6 {
        s.workspace.config.custom_panels.push(CustomPanelSpec {
            id: format!("custom-{i}"),
            name: format!("Very Long Custom Tool Panel Name Number {i}"),
            icon: WorkspaceIconId::Sparkles,
            items: vec![],
        });
    }
    let mut rt = make_ws_runtime(s, size::WINDOW_MIN);
    // Bottom Edit/Done rail button stays inside window height even with 6 custom panels at 680px
    let edit_btn = find_rect(&rt, "btn-rail-edit-workspace");
    assert!(
        edit_btn[1] + edit_btn[3] <= size::WINDOW_MIN.1,
        "btn-rail-edit-workspace pushed off-screen: {edit_btn:?}"
    );
    // Darkroom single-key shortcuts ('c' crop, 'g' grid, Left arrow) are blocked in Edit Mode
    rt.update(|s, tx| {
        for key in [Key::Text("c".into()), Key::Text("g".into()), Key::Left] {
            let ev = KeyEvent {
                key,
                mods: Mods::default(),
            };
            assert!(
                !handle_key(s, &ev, tx),
                "Shortcut leaked through Edit Mode: {ev:?}"
            );
        }
        assert!(!s.camera.crop_mode && !s.show_grid_browser);
    });
}

#[test]
fn studio_mode_default_switching_looks_remix_creative_stack_and_layout() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    assert!(rt.state.is_studio_mode());
    assert_eq!(rt.state.workspace_mode(), WorkspaceMode::Studio);
    assert_no_traffic_light_overlap(&rt, "studio-default");

    // Mode switcher pill, slim collapsible Scope strip, and reordered Studio cards render cleanly
    let mode_seg = find_rect(&rt, "toolbar-mode-seg");
    assert!(mode_seg[2] > 90.0 && mode_seg[3] >= 24.0);
    let mini_hist = find_rect(&rt, "studio-mini-histogram");
    assert!(
        mini_hist[2] > 280.0 && mini_hist[3] >= 20.0,
        "mini_hist={mini_hist:?}"
    );
    let dna = find_rect(&rt, "card-look-dna");
    let stack = find_rect(&rt, "card-creative-stack");
    let gallery = find_rect(&rt, "card-look-gallery");
    let qt = find_rect(&rt, "card-quick-tune");
    assert!(dna[2] > 280.0 && stack[2] > 280.0 && gallery[2] > 280.0 && qt[2] > 280.0);
    assert!(
        gallery[1] < stack[1],
        "Looks Gallery ({gallery:?}) must render above Effect Layers ({stack:?}) in Studio default"
    );

    // ⌘2 switches to Develop mode (revealing 7-tab rail); ⌘1 returns to Studio mode
    rt.update(|s, tx| {
        assert!(handle_key(
            s,
            &KeyEvent {
                key: Key::Text("2".into()),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            },
            tx,
        ));
        assert!(!s.is_studio_mode());
        assert_eq!(s.active_tab, InspectorTab::Light);

        assert!(handle_key(
            s,
            &KeyEvent {
                key: Key::Text("1".into()),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            },
            tx,
        ));
        assert!(s.is_studio_mode());
    });

    // Apply Look, Reroll Seed, Remix, Save Look, Suggest for Photo, and Reset with unified undo + MCP sync
    rt.update(|s, tx| {
        let look = darkrune_core::resolve_look("portra_400_cotton", None).unwrap();
        s.apply_creative_look_tx(&look, 1.0, tx);
        assert_eq!(
            s.recipe.active_look.as_ref().map(|m| m.id.as_str()),
            Some("portra_400_cotton")
        );
        assert!(!s.recipe.creative_layers.is_empty());
        assert!(s.history.can_undo());
        assert_eq!(
            s.mcp_shared_canvas
                .lock()
                .unwrap()
                .recipe
                .active_look
                .as_ref()
                .map(|m| m.id.as_str()),
            Some("portra_400_cotton")
        );

        let seed0 = s.recipe.look_seed;
        s.reroll_look_seed_tx(tx);
        assert_ne!(s.recipe.look_seed, seed0);

        s.remix_active_look_tx(tx);
        assert!(
            s.recipe
                .active_look
                .as_ref()
                .is_some_and(|m| !m.remixed_from.is_empty())
        );

        s.save_current_look_tx(Some("Test Studio Look"), tx);
        assert!(
            s.studio
                .user_looks
                .iter()
                .any(|l| l.name == "Test Studio Look")
        );

        s.suggest_looks_for_current_photo_tx(tx);
        assert!(!s.studio.suggestions.is_empty());

        s.reset_studio_look_tx(tx);
        assert!(s.recipe.creative_layers.is_empty());
        assert!(s.recipe.active_look.is_none());
    });

    // Studio verification scenes render with zero traffic-light or toolbar overlap even at WINDOW_MIN
    for (name, setup) in [
        ("studio", scene_studio as fn(&mut AppState)),
        ("creative-stack", scene_creative_stack as fn(&mut AppState)),
        ("look-remix", scene_look_remix as fn(&mut AppState)),
    ] {
        let mut s = AppState::default();
        setup(&mut s);
        let rt_min = make_ws_runtime(s, size::WINDOW_MIN);
        assert_no_traffic_light_overlap(&rt_min, name);
    }
}

#[test]
fn studio_p0_intensity_roundtrip_preserve_develop_reset_rehydrate_remix_save_and_hash() {
    use crate::studio_panel::MacroAction;
    use darkrune_core::{
        AdjustmentLayer, CreativeLayerKind, HealMode, HealSpot, LayerMaskItem, LookMacroTarget,
        MaskShape, WbPreset,
    };

    let mut base_state = AppState::default();
    base_state.recipe.exposure = 0.85;
    base_state.recipe.temperature = 0.22;
    base_state.recipe.wb_preset = WbPreset::Custom;
    base_state.recipe.sharpen = 0.45;
    base_state.recipe.clarity = 0.30;
    base_state.recipe.geometry.crop = [0.1, 0.1, 0.8, 0.8];
    base_state.recipe.heal_spots.push(HealSpot {
        id: "spot-1".to_owned(),
        target: [0.4, 0.4],
        source: [0.5, 0.4],
        radius: 0.03,
        feather: 0.5,
        opacity: 1.0,
        mode: HealMode::Heal,
    });
    let mut local = AdjustmentLayer::new("layer-1", "Subject Lift");
    local.masks.push(LayerMaskItem::new(MaskShape::Filled));
    base_state.recipe.layers.push(local);

    let mut rt = make_ws_runtime(base_state, size::WINDOW_DEFAULT);

    // 1. P0-1 & P0-2: Look apply preserves base develop + WB; macro tweak + Intensity 100->50->100 round-trips cleanly.
    rt.update(|s, tx| {
        let look = darkrune_core::resolve_look("portra_400_cotton", None).unwrap();
        s.apply_creative_look_tx(&look, 1.0, tx);

        assert!((s.recipe.exposure - 0.85).abs() < 1e-4);
        assert!((s.recipe.temperature - 0.22).abs() < 1e-4);
        assert!((s.recipe.sharpen - 0.45).abs() < 1e-4);
        assert!((s.recipe.clarity - 0.30).abs() < 1e-4);
        assert_eq!(s.recipe.geometry.crop, [0.1, 0.1, 0.8, 0.8]);
        assert_eq!(s.recipe.heal_spots.len(), 1);
        assert_eq!(s.recipe.layers.len(), 1);
        assert!(s.studio.look_base_recipe.is_some());
        assert!(!s.recipe.active_look.as_ref().unwrap().edited);

        // Tweak Grain macro to 130% -> marks edited = true
        s.update_studio_macro_tx(
            2,
            MacroAction::LookTarget(LookMacroTarget::GrainAmount),
            1.3,
            true,
            tx,
        );
        assert!(s.recipe.active_look.as_ref().unwrap().edited);
        let at_100 = s.recipe.clone();

        // Drag Look Intensity 100% -> 50% -> 0% -> 100% (must never compound or wipe macro tweaks!)
        s.update_studio_macro_tx(0, MacroAction::LookIntensity, 0.5, false, tx);
        s.update_studio_macro_tx(0, MacroAction::LookIntensity, 0.0, false, tx);
        assert!(
            (s.recipe.contrast - 0.0).abs() < 1e-4,
            "At 0% intensity, look contrast delta must revert to base develop"
        );
        s.update_studio_macro_tx(0, MacroAction::LookIntensity, 1.0, true, tx);

        assert!((s.recipe.contrast - at_100.contrast).abs() < 1e-4);
        assert!((s.recipe.vibrance - at_100.vibrance).abs() < 1e-4);
        assert_eq!(s.recipe.creative_layers.len(), at_100.creative_layers.len());
        for (a, b) in s.recipe.creative_layers.iter().zip(&at_100.creative_layers) {
            assert!(
                (a.opacity - b.opacity).abs() < 1e-4,
                "Layer {} opacity failed 100->50->0->100 round-trip: {} vs {}",
                a.id,
                a.opacity,
                b.opacity
            );
        }
        assert!(s.recipe.active_look.as_ref().unwrap().edited);

        // Reset clears ONLY creative state & look grade delta, preserving ALL base develop work!
        s.reset_studio_look_tx(tx);
        assert!(s.recipe.creative_layers.is_empty());
        assert!(s.recipe.active_look.is_none());
        assert_eq!(s.recipe.look_seed, 0);
        assert!((s.recipe.exposure - 0.85).abs() < 1e-4);
        assert!((s.recipe.temperature - 0.22).abs() < 1e-4);
        assert!((s.recipe.sharpen - 0.45).abs() < 1e-4);
        assert!((s.recipe.clarity - 0.30).abs() < 1e-4);
        assert_eq!(s.recipe.geometry.crop, [0.1, 0.1, 0.8, 0.8]);
        assert_eq!(s.recipe.heal_spots.len(), 1);
        assert_eq!(s.recipe.layers.len(), 1);

        // Fallback macros on Neutral Raw never clobber clarity or temperature
        s.update_studio_macro_tx(
            2,
            MacroAction::LookTarget(LookMacroTarget::GrainAmount),
            1.4,
            true,
            tx,
        );
        assert!((s.recipe.clarity - 0.30).abs() < 1e-4);
        assert!((s.recipe.temperature - 0.22).abs() < 1e-4);
    });

    // 2. P0-3: Studio state rehydrates cleanly on photo switch, undo/redo, and MCP live edit sync.
    rt.update(|s, tx| {
        // Ensure catalog has >= 2 demo photos
        assert!(s.catalog.entries.len() >= 2);
        let look = darkrune_core::resolve_look("cinestill_800t_halation", None).unwrap();
        s.apply_creative_look_tx(&look, 1.0, tx);
        assert_eq!(
            s.studio.active_look_def.as_ref().map(|l| l.id.as_str()),
            Some("cinestill_800t_halation")
        );

        // Switch to Photo B (which has NO active look) -> Photo A's look must NOT leak!
        s.switch_catalog_index_tx(1, tx);
        assert!(s.recipe.active_look.is_none());
        assert!(s.studio.active_look_def.is_none());
        assert!(s.studio.look_base_recipe.is_none());
        assert!(s.studio.macro_base_layers.is_empty());

        // Dragging intensity on Photo B must NEVER re-apply Photo A's CineStill look!
        s.update_studio_macro_tx(0, MacroAction::LookIntensity, 0.5, true, tx);
        assert!(s.recipe.active_look.is_none());
        assert!(s.recipe.creative_layers.is_empty());

        // Switch back to Photo A -> rehydrates CineStill cleanly
        s.switch_catalog_index_tx(0, tx);
        assert_eq!(
            s.studio.active_look_def.as_ref().map(|l| l.id.as_str()),
            Some("cinestill_800t_halation")
        );
        assert!(!s.studio.macro_base_layers.is_empty());

        // MCP live edit applying a different look rehydrates active_look_def & UI hash
        let mut mcp_recipe = s.recipe.clone();
        let polaroid = darkrune_core::resolve_look("polaroid_sx70_instant", None).unwrap();
        darkrune_core::apply_look_with_seed(
            &mut mcp_recipe,
            &polaroid,
            1.0,
            Some("demo"),
            true,
            darkrune_core::SeedOverride::UsePolicy,
        )
        .unwrap();
        s.apply_external_mcp_recipe_tx(mcp_recipe, "MCP Apply Polaroid".to_owned(), tx);
        assert_eq!(
            s.studio.active_look_def.as_ref().map(|l| l.id.as_str()),
            Some("polaroid_sx70_instant")
        );

        // Undo restores CineStill in active_look_def; Redo restores Polaroid
        s.undo_tx(tx);
        assert_eq!(
            s.studio.active_look_def.as_ref().map(|l| l.id.as_str()),
            Some("cinestill_800t_halation")
        );
        s.redo_tx(tx);
        assert_eq!(
            s.studio.active_look_def.as_ref().map(|l| l.id.as_str()),
            Some("polaroid_sx70_instant")
        );

        // 3. P1-13: Repeated Remix clicks remix from clean parent A without compounding ids/opacities.
        s.remix_active_look_tx(tx);
        s.remix_active_look_tx(tx);
        s.remix_active_look_tx(tx);
        for cl in &s.recipe.creative_layers {
            assert!(
                !cl.id.contains("a_a_") && !cl.id.contains("a_0_a_"),
                "Remix layer id compounded: {}",
                cl.id
            );
        }
        let remix_name = &s.recipe.active_look.as_ref().unwrap().name;
        assert_eq!(
            remix_name.matches('×').count(),
            1,
            "Remix name must stay 2-parent A × B, got: {remix_name}"
        );

        // 4. P1-17: Save Look rejects built-in collision, auto-suffixes duplicate saves, and pushes undo.
        s.save_current_look_tx(Some("portra_400_cotton"), tx);
        let id1 = s.recipe.active_look.as_ref().unwrap().id.clone();
        assert_ne!(id1, "portra_400_cotton", "must not overwrite built-in id");
        s.save_current_look_tx(Some("My Studio Look"), tx);
        let id2 = s.recipe.active_look.as_ref().unwrap().id.clone();
        s.save_current_look_tx(Some("My Studio Look"), tx);
        let id3 = s.recipe.active_look.as_ref().unwrap().id.clone();
        assert_ne!(
            id2, id3,
            "duplicate Save Look must auto-suffix instead of overwriting"
        );
        assert!(s.history.can_undo());

        // 5. P1-33: UI hash invalidates when layer.kind parameters or masks change via MCP.
        let key_before = s.inspector_controls_region_key();
        if let Some(first) = s.recipe.creative_layers.first_mut() {
            first.kind = CreativeLayerKind::Halation {
                amount: 1.23,
                threshold: 0.9,
                radius: 0.7,
                scatter: 0.6,
                red_shift: 0.8,
                tint: [1.0, 0.25, 0.1],
            };
        }
        let key_after_kind = s.inspector_controls_region_key();
        assert_ne!(
            key_before, key_after_kind,
            "UI hash must invalidate when layer.kind changes"
        );
        if let Some(first) = s.recipe.creative_layers.first_mut() {
            first.masks.push(LayerMaskItem::new(MaskShape::LumaRange {
                low: 0.2,
                high: 0.8,
                low_falloff: 0.1,
                high_falloff: 0.1,
            }));
        }
        let key_after_mask = s.inspector_controls_region_key();
        assert_ne!(
            key_after_kind, key_after_mask,
            "UI hash must invalidate when layer mask contents change"
        );
    });
}

#[test]
fn solo_mode_accordion_slim_scope_and_chrome_declutter() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);

    // 1. Default titlebar omits ThemeToggle (moved into Overlays popover), keeping it in all_builtins
    assert!(
        !rt.state
            .workspace
            .config
            .toolbar_right
            .contains(&ToolbarItemId::ThemeToggle)
    );
    assert!(ToolbarItemId::all_builtins().contains(&ToolbarItemId::ThemeToggle));

    // 2. Slim Studio Scope expands from ~24pt strip to full RGB waveform and hashes into controls key
    assert!(!rt.state.studio_scope_open);
    let collapsed = find_rect(&rt, "studio-mini-histogram");
    assert!(
        collapsed[3] >= 20.0 && collapsed[3] <= 30.0,
        "{collapsed:?}"
    );
    let ctrl_before = rt.state.inspector_controls_region_key();
    rt.update(|s, tx| {
        s.studio_scope_open = true;
        s.bump_inspector_rev();
        tx.instant();
    });
    assert_ne!(ctrl_before, rt.state.inspector_controls_region_key());
    rt.frame(1.0 / 60.0);
    let expanded = find_rect(&rt, "studio-mini-histogram");
    assert!(
        expanded[3] >= collapsed[3] + 28.0,
        "expanded={expanded:?} collapsed={collapsed:?}"
    );

    // 3. Status bar region key invalidates on Studio <-> Develop mode switch
    let st_studio = rt.state.status_region_key();
    rt.update(|s, tx| s.set_workspace_mode_tx(WorkspaceMode::Develop, tx));
    let st_develop = rt.state.status_region_key();
    assert_ne!(st_studio, st_develop);

    // 4. Solo Mode accordion auto-collapses siblings while keeping LayersStack + LocalAdjustments paired
    rt.update(|s, tx| {
        s.set_active_tab(InspectorTab::Light);
        s.set_solo_mode_tx(true, tx);
        assert!(s.workspace.config.solo_mode);
        s.wb_open = true;
        s.tone_open = true;
        s.toggle_tool_card_open(ToolCardId::Levels);
        assert!(s.levels_open);
        assert!(!s.wb_open);
        assert!(!s.tone_open);
        assert!(!s.base_open);

        // LayersStack + LocalAdjustments stay paired under Solo Mode
        s.set_active_tab(InspectorTab::Layers);
        s.layers_open = true;
        s.local_adj_open = true;
        s.masks_open = true;
        s.open_tool_card(ToolCardId::LocalAdjustments);
        assert!(s.local_adj_open);
        assert!(s.layers_open);
        assert!(!s.masks_open);
        assert!(!s.heal_open);

        // Command Palette toggles Solo Mode cleanly
        assert!(s.execute_command_palette_item("action:toggle_solo_mode", Some(tx)));
        assert!(!s.workspace.config.solo_mode);
    });

    // 5. Overlays popover has 2 tabs: Overlays (diagnostics/masks/proofing) & View & Light
    rt.update(|s, _| {
        s.overlays_popover_open = true;
        s.overlays_popover_tab = crate::state::OverlaysPopoverTab::Overlays;
    });
    rt.frame(1.0 / 60.0);
    let tabs_rect = find_rect(&rt, "overlays-popover-tabs");
    assert!(
        tabs_rect[2] > 180.0 && tabs_rect[3] >= 24.0,
        "{tabs_rect:?}"
    );
    let _ = find_rect(&rt, "ov-clipping");
    let _ = find_rect(&rt, "ov-mask-mode");
    let _ = find_rect(&rt, "ov-soft-proof");

    rt.update(|s, _| s.overlays_popover_tab = crate::state::OverlaysPopoverTab::ViewLight);
    rt.frame(1.0 / 60.0);
    let theme_seg = find_rect(&rt, "overlays-theme-mode");
    assert!(
        theme_seg[2] > 100.0 && theme_seg[3] >= 20.0,
        "{theme_seg:?}"
    );
    let shadows_seg = find_rect(&rt, "overlays-ambient-shadows");
    assert!(
        shadows_seg[2] > 100.0 && shadows_seg[3] >= 20.0,
        "{shadows_seg:?}"
    );
    let _ = find_rect(&rt, "overlays-open-appearance-settings");
}

#[test]
fn develop_progressive_disclosure_detail_nr_and_info_collapsible_cards() {
    let mut s = AppState::default();
    assert_eq!(InspectorTab::Metadata.label(), "Info");
    assert!(!s.base_open);
    assert!(!s.normalize.open);
    assert!(!s.nr_advanced_open);
    assert!(s.iptc_open);
    assert!(!s.batch_rename_open);
    assert!(!s.smart_albums_open);

    // Detail tab: NR shows Fine & Moiré disclosure row when NR card is opened
    s.set_active_tab(InspectorTab::Detail);
    s.nr_open = true;
    let mut rt = make_ws_runtime(s, size::WINDOW_DEFAULT);
    let nr_disc = find_rect(&rt, "disc-nr-advanced");
    assert!(nr_disc[2] > 200.0 && nr_disc[3] >= 20.0, "{nr_disc:?}");

    // Info tab: IPTC open by default; Batch Rename & Smart Albums collapsed; Solo Mode toggles cleanly
    rt.update(|s, tx| {
        s.set_active_tab(InspectorTab::Metadata);
        s.set_solo_mode_tx(true, tx);
        tx.instant();
    });
    rt.frame(1.0 / 60.0);
    let iptc_open_rect = find_rect(&rt, "card-iptc-metadata");
    let rename_closed_rect = find_rect(&rt, "card-batch-rename");
    let albums_closed_rect = find_rect(&rt, "card-smart-albums");
    assert!(
        iptc_open_rect[3] > rename_closed_rect[3] + 80.0,
        "IPTC should start expanded above collapsed Batch Rename: iptc={iptc_open_rect:?} rename={rename_closed_rect:?}"
    );
    assert!(
        albums_closed_rect[3] < 80.0,
        "Smart Albums should start collapsed: {albums_closed_rect:?}"
    );

    rt.update(|s, tx| {
        s.toggle_tool_card_open(ToolCardId::BatchRename);
        tx.instant();
    });
    assert!(rt.state.batch_rename_open);
    assert!(!rt.state.iptc_open);
    assert!(!rt.state.smart_albums_open);
}

#[test]
fn escape_blurs_focused_text_input_before_closing_settings_and_overlays() {
    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    let esc = KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    };

    rt.update(|s, tx| {
        // 1. Settings open with focused sidebar search: first Esc blurs search, keeps Settings open.
        s.set_show_settings_tx(true, tx);
        s.settings_search.focused = true;
        assert!(s.show_settings);
        assert!(s.any_text_input_focused());

        assert!(handle_key(s, &esc, tx));
        assert!(
            !s.settings_search.focused,
            "first Esc must blur focused settings search input"
        );
        assert!(
            !s.any_text_input_focused(),
            "no text inputs should remain focused after Esc blur"
        );
        assert!(
            s.show_settings,
            "first Esc must NOT close Settings while blurring a focused search input"
        );

        // 2. Second Esc now closes Settings cleanly.
        assert!(handle_key(s, &esc, tx));
        assert!(!s.show_settings, "second Esc should close Settings");

        // 3. Grid Browser search blur does not cancel loupe behind it, and toggling Grid Browser
        //    dismisses an open overlays popover.
        s.overlays_popover_open = true;
        s.toggle_grid_browser_tx(tx);
        assert!(s.show_grid_browser);
        assert!(
            !s.overlays_popover_open,
            "toggle_grid_browser_tx must dismiss overlays_popover_open"
        );
        s.camera.loupe_enabled = true;
        s.browser_search_edit.focused = true;
        assert!(handle_key(s, &esc, tx));
        assert!(!s.browser_search_edit.focused);
        assert!(
            s.camera.loupe_enabled,
            "first Esc must blur Grid Browser search without toggling off loupe"
        );
    });
}

#[test]
fn brand_button_toggles_settings_without_duplicate_right_settings_button_and_switches_icon_live() {
    use crate::app_icon::AppIconVariant;

    let mut rt = make_ws_runtime(AppState::default(), size::WINDOW_DEFAULT);
    rt.frame(0.0);

    // 1. Old right-side Settings button is gone; top-left Darkrune brand button is present.
    assert!(
        rt.elements()
            .iter()
            .all(|e| e.key.as_deref() != Some("btn-toolbar-settings")),
        "separate right-side Settings toolbar button must be removed"
    );
    let brand_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("btn-brand-settings"))
        .expect("top-left Darkrune brand Settings button must render")
        .target;
    assert!(!rt.state.show_settings);

    // 2. Clicking the top-left Darkrune button opens Settings (not Command Palette).
    let bx = brand_rect[0] + brand_rect[2] * 0.5;
    let by = brand_rect[1] + brand_rect[3] * 0.5;
    rt.pointer_move(bx, by);
    rt.pointer_down(bx, by);
    rt.pointer_up(bx, by);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.show_settings,
        "clicking top-left Darkrune button must open Settings"
    );
    assert!(
        !rt.state.command_palette.open,
        "top-left Darkrune button must no longer open Command Palette"
    );

    // 3. Clicking Carmine icon in Settings updates state and top-left titlebar brand icon live.
    let carmine_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("settings-app-icon-carmine_sulfur"))
        .expect("Carmine app icon tile must render in Settings")
        .target;
    let cx = carmine_rect[0] + carmine_rect[2] * 0.5;
    let cy = carmine_rect[1] + carmine_rect[3] * 0.5;
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.appearance.app_icon, AppIconVariant::CarmineSulfur);
    assert!(
        rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("brand-icon-carmine_sulfur") && e.target[1] < size::TITLEBAR_H
        }),
        "titlebar brand icon must switch live to Carmine & Sulfur"
    );

    // 4. Clicking top-left Darkrune button again toggles Settings closed.
    rt.pointer_move(bx, by);
    rt.pointer_down(bx, by);
    rt.pointer_up(bx, by);
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.show_settings,
        "second click on top-left Darkrune button must close Settings"
    );
}
