//! Runtime state, iOS-style jiggle kinematics, drag-to-reorder engine, and `AppState`
//! mutators for the customizable Left/Right darkroom workspace.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use rune::{Haptic, TextEdit, Tx};
use rune_editor_core::{
    BuiltInTabId, CustomButtonAction, CustomButtonSpec, CustomPanelItem, CustomPanelSpec,
    InspectorSide, ToolCardId, ToolbarItemId, WorkspaceIconId, WorkspaceLayoutConfig,
};

use crate::state::{AppState, InspectorTab};

#[path = "workspace_drag.rs"]
mod drag;
pub use drag::{JigglePose, WorkspaceDragState, WorkspaceDragTarget, jiggle_pose, jiggle_seed};

#[inline]
pub const fn tab_to_builtin(tab: InspectorTab) -> BuiltInTabId {
    match tab {
        InspectorTab::Studio => BuiltInTabId::Studio,
        InspectorTab::Light => BuiltInTabId::Light,
        InspectorTab::Color => BuiltInTabId::Color,
        InspectorTab::Detail => BuiltInTabId::Detail,
        InspectorTab::Crop => BuiltInTabId::Crop,
        InspectorTab::Layers => BuiltInTabId::Layers,
        InspectorTab::Presets => BuiltInTabId::Presets,
        InspectorTab::Metadata => BuiltInTabId::Metadata,
    }
}

/// Active inspector selection: Studio mode, one of the 7 built-in Develop tabs, or a user custom panel ID.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ActiveInspectorPanel {
    BuiltIn(InspectorTab),
    Custom(String),
}

/// Zero-allocation borrowed view of the resolved active inspector panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivePanelRef<'a> {
    BuiltIn(InspectorTab),
    Custom(&'a str),
}

impl Default for ActiveInspectorPanel {
    fn default() -> Self {
        Self::BuiltIn(InspectorTab::Studio)
    }
}

impl ActiveInspectorPanel {
    pub fn slug(&self) -> String {
        match self {
            Self::BuiltIn(tab) => format!("builtin:{}", tab_to_builtin(*tab).slug()),
            Self::Custom(id) => format!("custom:{id}"),
        }
    }
}

/// Modal editor state for creating or renaming a custom inspector panel.
/// The text buffer lives directly on `WorkspaceRuntimeState::panel_name_edit` so
/// Rune's `TextInput::on_edit` callback is always infallible even during unmount.
#[derive(Clone, Debug)]
pub struct PanelEditorState {
    pub editing_id: Option<String>,
    pub icon: WorkspaceIconId,
}

fn trailing_numeric_suffix(id: &str) -> u64 {
    id.rsplit('-')
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

fn seed_next_id_seq(cfg: &WorkspaceLayoutConfig) -> u64 {
    let mut max_seq = 0_u64;
    for p in &cfg.custom_panels {
        max_seq = max_seq.max(trailing_numeric_suffix(&p.id));
        for item in &p.items {
            if let CustomPanelItem::Action { button } = item {
                max_seq = max_seq.max(trailing_numeric_suffix(&button.id));
            }
        }
    }
    for item in cfg.toolbar_center.iter().chain(&cfg.toolbar_right) {
        if let ToolbarItemId::CustomAction { button } = item {
            max_seq = max_seq.max(trailing_numeric_suffix(&button.id));
        }
    }
    max_seq.saturating_add(1).max(1)
}

/// Runtime workspace state embedded inside [`AppState`].
pub struct WorkspaceRuntimeState {
    pub config: WorkspaceLayoutConfig,
    pub edit_mode: bool,
    pub active_panel: ActiveInspectorPanel,
    pub jiggle_time: f64,
    pub jiggle_tick: u64,
    pub layout_rev: u64,
    pub drag: Option<WorkspaceDragState>,
    pub item_rects: RefCell<HashMap<String, [f32; 4]>>,
    pub add_tool_picker_open: bool,
    pub add_toolbar_picker_open: bool,
    pub panel_editor: Option<PanelEditorState>,
    pub panel_name_edit: TextEdit,
    pub next_id_seq: u64,
}

impl Default for WorkspaceRuntimeState {
    fn default() -> Self {
        Self::with_config(WorkspaceLayoutConfig::default())
    }
}

impl WorkspaceRuntimeState {
    pub fn with_config(config: WorkspaceLayoutConfig) -> Self {
        let config = config.sanitized();
        let next_id_seq = seed_next_id_seq(&config);
        Self {
            config,
            edit_mode: false,
            active_panel: ActiveInspectorPanel::BuiltIn(InspectorTab::Studio),
            jiggle_time: 0.0,
            jiggle_tick: 0,
            layout_rev: 0,
            drag: None,
            item_rects: RefCell::new(HashMap::new()),
            add_tool_picker_open: false,
            add_toolbar_picker_open: false,
            panel_editor: None,
            panel_name_edit: TextEdit::new(""),
            next_id_seq,
        }
    }

    pub fn any_text_focused(&self) -> bool {
        self.panel_editor.is_some() && self.panel_name_edit.focused
    }

    pub fn any_modal_or_picker_open(&self) -> bool {
        self.panel_editor.is_some() || self.add_tool_picker_open || self.add_toolbar_picker_open
    }

    pub fn active_custom_panel(&self) -> Option<&CustomPanelSpec> {
        match &self.active_panel {
            ActiveInspectorPanel::Custom(id) => {
                self.config.custom_panels.iter().find(|p| p.id == *id)
            }
            ActiveInspectorPanel::BuiltIn(_) => None,
        }
    }

    pub fn record_item_rect(&self, key: &str, rect: [f32; 4]) {
        let mut map = self.item_rects.borrow_mut();
        if let Some(slot) = map.get_mut(key) {
            *slot = rect;
        } else {
            map.insert(key.to_owned(), rect);
        }
    }

    pub fn next_unique_id(&mut self, prefix: &str) -> String {
        let seq = self.next_id_seq;
        self.next_id_seq = self.next_id_seq.wrapping_add(1).max(1);
        format!("{prefix}-{seq}")
    }

    pub fn next_unique_id_avoiding(
        &mut self,
        prefix: &str,
        mut exists: impl FnMut(&str) -> bool,
    ) -> String {
        loop {
            let candidate = self.next_unique_id(prefix);
            if !exists(&candidate) {
                return candidate;
            }
        }
    }

    pub fn is_dragging_id(&self, id: &str) -> bool {
        self.drag
            .as_ref()
            .is_some_and(|d| d.active && d.target.id() == id)
    }

    pub fn drag_visual_delta(&self, id: &str) -> Option<f32> {
        self.drag
            .as_ref()
            .filter(|d| d.active && d.target.id() == id)
            .map(|d| d.visual_delta)
    }

    pub fn panel_item_keys(&self, panel: &ActiveInspectorPanel) -> Vec<String> {
        match panel {
            ActiveInspectorPanel::BuiltIn(tab) => self
                .config
                .cards_for_tab(tab_to_builtin(*tab))
                .into_iter()
                .map(|c| format!("tool:{}", c.slug()))
                .collect(),
            ActiveInspectorPanel::Custom(id) => self
                .config
                .custom_panels
                .iter()
                .find(|p| p.id == *id)
                .map(|p| p.items.iter().map(CustomPanelItem::item_key).collect())
                .unwrap_or_default(),
        }
    }

    pub fn toolbar_cluster_keys(&self, right_cluster: bool) -> Vec<String> {
        let slice = if right_cluster {
            &self.config.toolbar_right
        } else {
            &self.config.toolbar_center
        };
        slice.iter().map(ToolbarItemId::item_key).collect()
    }
}

pub(super) fn reorder_vec<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || to >= items.len() || from == to {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

impl AppState {
    pub(crate) fn bump_workspace_ui(&mut self, chrome: bool, inspector: bool) {
        self.workspace.layout_rev = self.workspace.layout_rev.wrapping_add(1);
        if chrome {
            self.bump_chrome_rev();
        }
        if inspector {
            self.bump_inspector_rev();
        }
    }

    pub(super) fn commit_ws(&mut self, persist: bool, haptic: bool, tx: &mut Tx) {
        if haptic && self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        self.bump_workspace_ui(true, true);
        if persist && !cfg!(test) && !self.ephemeral_scene {
            let _ = self.workspace.config.save();
        }
        self.sync_window_state(tx);
    }

    pub fn workspace_any_text_focused(&self) -> bool {
        self.workspace.any_text_focused()
    }

    /// Zero-allocation borrowed view of the active inspector panel.
    pub fn resolved_active_panel_ref(&self) -> ActivePanelRef<'_> {
        match &self.workspace.active_panel {
            ActiveInspectorPanel::BuiltIn(_) => ActivePanelRef::BuiltIn(self.active_tab),
            ActiveInspectorPanel::Custom(id)
                if self
                    .workspace
                    .config
                    .custom_panels
                    .iter()
                    .any(|p| p.id == *id) =>
            {
                ActivePanelRef::Custom(id.as_str())
            }
            ActiveInspectorPanel::Custom(_) => ActivePanelRef::BuiltIn(self.active_tab),
        }
    }

    /// Owned effective active inspector panel, honoring direct `self.active_tab` writes
    /// when a built-in tab is selected and falling back safely if a custom panel was removed.
    pub fn resolved_active_panel(&self) -> ActiveInspectorPanel {
        match self.resolved_active_panel_ref() {
            ActivePanelRef::BuiltIn(tab) => ActiveInspectorPanel::BuiltIn(tab),
            ActivePanelRef::Custom(id) => ActiveInspectorPanel::Custom(id.to_owned()),
        }
    }

    /// Returns `true` when the active built-in tab or custom panel currently hosts `card`.
    pub fn active_panel_contains(&self, card: ToolCardId) -> bool {
        match self.resolved_active_panel_ref() {
            ActivePanelRef::BuiltIn(tab) => {
                let bt = tab_to_builtin(tab);
                if let Some(cards) = self.workspace.config.tab_cards.get(&bt) {
                    cards.contains(&card)
                } else {
                    ToolCardId::default_cards_for_tab(bt).contains(&card)
                }
            }
            ActivePanelRef::Custom(id) => self
                .workspace
                .config
                .custom_panels
                .iter()
                .find(|p| p.id == id)
                .is_some_and(|p| {
                    p.items
                        .iter()
                        .any(|it| matches!(it, CustomPanelItem::Tool { card: c } if *c == card))
                }),
        }
    }

    /// Ensures the develop canvas and inspector rail are visible before entering Edit Mode
    /// or creating a custom panel from Settings / Grid / Export / Menu / Command Palette.
    pub fn reveal_develop_inspector(&mut self) {
        self.show_settings = false;
        self.show_export = false;
        self.show_grid_browser = false;
        self.show_inspector = true;
    }

    /// Quietly exits Edit Mode and clears transient workspace overlays/drags when switching
    /// into Settings, Export, Grid Browser, or hiding the inspector rail.
    pub(crate) fn exit_workspace_edit_mode_silent(&mut self) {
        let was_active = self.workspace.edit_mode
            || self.workspace.drag.is_some()
            || self.workspace.any_modal_or_picker_open();
        self.workspace.edit_mode = false;
        self.workspace.drag = None;
        self.workspace.add_tool_picker_open = false;
        self.workspace.add_toolbar_picker_open = false;
        self.workspace.panel_editor = None;
        self.workspace.panel_name_edit.focused = false;
        self.workspace.jiggle_time = 0.0;
        self.workspace.item_rects.borrow_mut().clear();
        if was_active {
            self.bump_workspace_ui(true, true);
        }
    }

    pub fn set_add_tool_picker_open(&mut self, open: bool) {
        self.workspace.add_tool_picker_open = open;
        if open {
            self.overlays_popover_open = false;
            self.workspace.add_toolbar_picker_open = false;
            self.workspace.panel_editor = None;
            self.workspace.panel_name_edit.focused = false;
        }
        self.bump_workspace_ui(false, true);
    }

    pub fn set_add_toolbar_picker_open(&mut self, open: bool) {
        self.workspace.add_toolbar_picker_open = open;
        if open {
            self.overlays_popover_open = false;
            self.workspace.add_tool_picker_open = false;
            self.workspace.panel_editor = None;
            self.workspace.panel_name_edit.focused = false;
        }
        self.bump_workspace_ui(true, false);
    }

    pub fn toggle_workspace_edit_mode_tx(&mut self, tx: &mut Tx) {
        self.set_workspace_edit_mode_tx(!self.workspace.edit_mode, tx);
    }

    pub fn set_workspace_edit_mode_tx(&mut self, enabled: bool, tx: &mut Tx) {
        if enabled {
            self.reveal_develop_inspector();
        }
        if self.workspace.edit_mode == enabled {
            if enabled {
                self.bump_workspace_ui(true, true);
            }
            return;
        }
        self.workspace.edit_mode = enabled;
        self.workspace.drag = None;
        self.workspace.add_tool_picker_open = false;
        self.workspace.add_toolbar_picker_open = false;
        self.workspace.panel_editor = None;
        self.workspace.panel_name_edit.focused = false;
        if enabled {
            self.overlays_popover_open = false;
            self.dismiss_hovered_info();
            if !rune::tooling::is_headless() {
                tx.wake_after(Duration::from_millis(8));
            }
        } else {
            self.workspace.jiggle_time = 0.0;
            self.workspace.item_rects.borrow_mut().clear();
        }
        self.commit_ws(false, true, tx);
    }

    pub fn set_inspector_side_tx(&mut self, side: InspectorSide, tx: &mut Tx) {
        if self.workspace.config.inspector_side != side {
            self.workspace.config.inspector_side = side;
            self.workspace.drag = None;
            self.workspace.item_rects.borrow_mut().clear();
            self.commit_ws(true, true, tx);
        }
    }

    pub fn set_pin_histogram_tx(&mut self, pin: bool, tx: &mut Tx) {
        if self.workspace.config.pin_histogram != pin {
            self.workspace.config.pin_histogram = pin;
            self.commit_ws(true, true, tx);
        }
    }

    pub fn set_solo_mode(&mut self, enabled: bool) {
        if self.workspace.config.solo_mode != enabled {
            self.workspace.config.solo_mode = enabled;
            self.last_menu_hash.set(0);
            self.bump_workspace_ui(false, true);
        }
    }

    pub fn set_solo_mode_tx(&mut self, enabled: bool, tx: &mut Tx) {
        if self.workspace.config.solo_mode != enabled {
            self.workspace.config.solo_mode = enabled;
            self.last_menu_hash.set(0);
            self.commit_ws(true, true, tx);
        }
    }

    fn tool_card_open_mut(&mut self, card: ToolCardId) -> Option<&mut bool> {
        match card {
            ToolCardId::CreativeStack => Some(&mut self.studio.creative_stack_open),
            ToolCardId::LookGallery => Some(&mut self.studio.look_gallery_open),
            ToolCardId::QuickTune => Some(&mut self.studio.quick_tune_open),
            ToolCardId::BaseCharacteristics => Some(&mut self.base_open),
            ToolCardId::FilmNegative => Some(&mut self.film_neg_open),
            ToolCardId::WhiteBalance => Some(&mut self.wb_open),
            ToolCardId::ExposureTone => Some(&mut self.tone_open),
            ToolCardId::Levels => Some(&mut self.levels_open),
            ToolCardId::ToneCurve => Some(&mut self.curve_open),
            ToolCardId::ColorBalance => Some(&mut self.color_balance_open),
            ToolCardId::Normalize => Some(&mut self.normalize.open),
            ToolCardId::Presence => Some(&mut self.presence_open),
            ToolCardId::BlackAndWhite => Some(&mut self.bw_open),
            ToolCardId::ColorEditor => Some(&mut self.hsl_open),
            ToolCardId::Clarity => Some(&mut self.clarity_open),
            ToolCardId::Sharpening => Some(&mut self.sharpen_open),
            ToolCardId::NoiseReduction => Some(&mut self.nr_open),
            ToolCardId::FilmGrain => Some(&mut self.grain_open),
            ToolCardId::Vignetting => Some(&mut self.vignette_open),
            ToolCardId::Crop => Some(&mut self.crop_open),
            ToolCardId::Rotate => Some(&mut self.rotate_open),
            ToolCardId::Keystone => Some(&mut self.keystone_open),
            ToolCardId::LensCorrection => Some(&mut self.lens_open),
            ToolCardId::CompositionGrid => Some(&mut self.grid_open),
            ToolCardId::LayersStack => Some(&mut self.layers_open),
            ToolCardId::CombineMasks => Some(&mut self.masks_open),
            ToolCardId::LocalAdjustments => Some(&mut self.local_adj_open),
            ToolCardId::HealClone => Some(&mut self.heal_open),
            ToolCardId::BuiltInStyles => Some(&mut self.styles_open),
            ToolCardId::VirtualVariants => Some(&mut self.variants_open),
            ToolCardId::UserStyles => Some(&mut self.user_styles_open),
            ToolCardId::AdjustmentsClipboard => Some(&mut self.clipboard_open),
            ToolCardId::IptcMetadata => Some(&mut self.iptc_open),
            ToolCardId::BatchRename => Some(&mut self.batch_rename_open),
            ToolCardId::SmartAlbums => Some(&mut self.smart_albums_open),
            ToolCardId::LookDna | ToolCardId::Histogram => None,
        }
    }

    fn active_panel_tool_cards(&self) -> Vec<ToolCardId> {
        match self.resolved_active_panel_ref() {
            ActivePanelRef::BuiltIn(tab) => {
                self.workspace.config.cards_for_tab(tab_to_builtin(tab))
            }
            ActivePanelRef::Custom(id) => self
                .workspace
                .config
                .custom_panels
                .iter()
                .find(|p| p.id == id)
                .map(|p| {
                    p.items
                        .iter()
                        .filter_map(|it| match it {
                            CustomPanelItem::Tool { card } => Some(*card),
                            CustomPanelItem::Action { .. } => None,
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    fn set_single_card_open(&mut self, card: ToolCardId, open: bool) {
        if let Some(slot) = self.tool_card_open_mut(card) {
            *slot = open;
        }
        if card == ToolCardId::ColorEditor && !open {
            self.camera.view_color_range = -1;
        }
    }

    /// Sets a collapsible tool card's open state, enforcing Solo Mode accordion discipline
    /// (auto-collapsing sibling cards in the active panel while keeping contextual
    /// `LocalAdjustments` paired with `LayersStack`).
    pub fn set_tool_card_open(&mut self, card: ToolCardId, open: bool) {
        self.set_single_card_open(card, open);
        if open {
            // Smart Studio secondary drawer mutual exclusion even when Solo Mode is off.
            match card {
                ToolCardId::CreativeStack => {
                    self.set_single_card_open(ToolCardId::QuickTune, false);
                }
                ToolCardId::QuickTune => {
                    self.set_single_card_open(ToolCardId::CreativeStack, false);
                }
                _ => {}
            }
            if self.workspace.config.solo_mode {
                let mut siblings = self.active_panel_tool_cards();
                if !siblings.contains(&card) {
                    siblings = ToolCardId::default_cards_for_tab(card.category());
                }
                for other in siblings {
                    if other == card {
                        continue;
                    }
                    // Keep contextual Local Adjustments paired with Layers Stack.
                    if matches!(
                        (card, other),
                        (ToolCardId::LayersStack, ToolCardId::LocalAdjustments)
                            | (ToolCardId::LocalAdjustments, ToolCardId::LayersStack)
                    ) {
                        continue;
                    }
                    self.set_single_card_open(other, false);
                }
            }
        }
        self.bump_inspector_rev();
    }

    /// Expands `card` and collapses sibling cards if Solo Mode is active.
    pub fn open_tool_card(&mut self, card: ToolCardId) {
        self.set_tool_card_open(card, true);
    }

    /// Toggles `card` open/closed via centralized Solo Mode accordion logic.
    pub fn toggle_tool_card_open(&mut self, card: ToolCardId) {
        let currently_open = self.tool_card_open_mut(card).is_some_and(|b| *b);
        self.set_tool_card_open(card, !currently_open);
    }

    pub fn select_inspector_panel(&mut self, panel: ActiveInspectorPanel) {
        match panel {
            ActiveInspectorPanel::BuiltIn(tab) => self.set_active_tab(tab),
            ActiveInspectorPanel::Custom(id)
                if self
                    .workspace
                    .config
                    .custom_panels
                    .iter()
                    .any(|p| p.id == id) =>
            {
                self.workspace.active_panel = ActiveInspectorPanel::Custom(id);
                self.workspace.drag = None;
                self.workspace.item_rects.borrow_mut().clear();
                self.camera.view_color_range = -1;
                self.dismiss_hovered_info();
                self.clear_all_pickers();
                if self.active_panel_contains(ToolCardId::IptcMetadata)
                    || self.active_panel_contains(ToolCardId::BatchRename)
                {
                    crate::metadata_view::on_tab_opened(self);
                }
                self.bump_workspace_ui(false, true);
            }
            _ => {}
        }
    }

    pub(super) fn move_panel_item_in_config(
        &mut self,
        panel: &ActiveInspectorPanel,
        from: usize,
        to: usize,
    ) -> bool {
        match panel {
            ActiveInspectorPanel::BuiltIn(tab) => {
                let id = tab_to_builtin(*tab);
                let mut cards = self.workspace.config.cards_for_tab(id);
                reorder_vec(&mut cards, from, to) && {
                    self.workspace.config.tab_cards.insert(id, cards);
                    true
                }
            }
            ActiveInspectorPanel::Custom(id) => self
                .workspace
                .config
                .custom_panels
                .iter_mut()
                .find(|p| p.id == *id)
                .is_some_and(|p| reorder_vec(&mut p.items, from, to)),
        }
    }

    pub fn move_active_panel_item_tx(&mut self, from: usize, to: usize, tx: &mut Tx) {
        let panel = self.resolved_active_panel();
        if self.move_panel_item_in_config(&panel, from, to) {
            self.commit_ws(true, true, tx);
        }
    }

    pub fn remove_active_panel_item_tx(&mut self, idx: usize, tx: &mut Tx) {
        let removed = match self.resolved_active_panel() {
            ActiveInspectorPanel::BuiltIn(tab) => {
                let id = tab_to_builtin(tab);
                let mut cards = self.workspace.config.cards_for_tab(id);
                if idx < cards.len() {
                    cards.remove(idx);
                    self.workspace.config.tab_cards.insert(id, cards);
                    true
                } else {
                    false
                }
            }
            ActiveInspectorPanel::Custom(id) => self
                .workspace
                .config
                .custom_panels
                .iter_mut()
                .find(|p| p.id == id)
                .is_some_and(|p| {
                    idx < p.items.len() && {
                        p.items.remove(idx);
                        true
                    }
                }),
        };
        if removed {
            self.workspace.drag = None;
            self.commit_ws(true, true, tx);
        }
    }

    pub fn add_tool_to_active_panel_tx(&mut self, card: ToolCardId, tx: &mut Tx) {
        let added = match self.resolved_active_panel() {
            ActiveInspectorPanel::BuiltIn(tab) => {
                let id = tab_to_builtin(tab);
                let mut cards = self.workspace.config.cards_for_tab(id);
                if !cards.contains(&card) {
                    cards.push(card);
                    self.workspace.config.tab_cards.insert(id, cards);
                    true
                } else {
                    false
                }
            }
            ActiveInspectorPanel::Custom(id) => {
                self.workspace
                    .config
                    .custom_panels
                    .iter_mut()
                    .find(|p| p.id == id)
                    .is_some_and(|p| {
                        let dup = p.items.iter().any(
                            |it| matches!(it, CustomPanelItem::Tool { card: c } if *c == card),
                        );
                        !dup && {
                            p.items.push(CustomPanelItem::Tool { card });
                            true
                        }
                    })
            }
        };
        if added {
            self.commit_ws(true, true, tx);
        }
    }

    pub fn add_action_to_active_panel_tx(&mut self, action: CustomButtonAction, tx: &mut Tx) {
        let ActiveInspectorPanel::Custom(panel_id) = self.resolved_active_panel() else {
            return;
        };
        let existing_ids: Vec<String> = self
            .workspace
            .config
            .custom_panels
            .iter()
            .find(|p| p.id == panel_id)
            .map(|p| {
                p.items
                    .iter()
                    .filter_map(|it| match it {
                        CustomPanelItem::Action { button } => Some(button.id.clone()),
                        CustomPanelItem::Tool { .. } => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let btn_id = self
            .workspace
            .next_unique_id_avoiding("panel-act", |id| existing_ids.iter().any(|e| e == id));
        let Some(panel) = self
            .workspace
            .config
            .custom_panels
            .iter_mut()
            .find(|p| p.id == panel_id)
        else {
            return;
        };
        panel.items.push(CustomPanelItem::Action {
            button: CustomButtonSpec {
                id: btn_id,
                label: None,
                icon: None,
                action,
            },
        });
        self.commit_ws(true, true, tx);
    }

    pub fn restore_active_tab_defaults_tx(&mut self, tx: &mut Tx) {
        if let ActiveInspectorPanel::BuiltIn(tab) = self.resolved_active_panel()
            && self
                .workspace
                .config
                .tab_cards
                .remove(&tab_to_builtin(tab))
                .is_some()
        {
            self.commit_ws(true, true, tx);
        }
    }

    pub fn open_panel_editor_tx(&mut self, editing_id: Option<&str>, tx: Option<&mut Tx>) {
        let (resolved_id, initial_name, icon) = if let Some(pid) = editing_id {
            let Some(existing) = self
                .workspace
                .config
                .custom_panels
                .iter()
                .find(|p| p.id == pid)
            else {
                return;
            };
            (
                Some(existing.id.clone()),
                existing.name.clone(),
                existing.icon,
            )
        } else {
            (None, String::new(), WorkspaceIconId::Sparkles)
        };
        self.reveal_develop_inspector();
        self.overlays_popover_open = false;
        self.workspace.add_tool_picker_open = false;
        self.workspace.add_toolbar_picker_open = false;
        self.workspace.panel_name_edit = TextEdit::new(&initial_name);
        self.workspace.panel_name_edit.focused = true;
        self.workspace.panel_editor = Some(PanelEditorState {
            editing_id: resolved_id,
            icon,
        });
        if let Some(t) = tx {
            t.focus("ws-panel-name-input", false);
        }
        self.bump_workspace_ui(false, true);
    }

    pub fn open_new_panel_editor(&mut self) {
        self.open_panel_editor_tx(None, None);
    }

    pub fn open_new_panel_editor_tx(&mut self, tx: &mut Tx) {
        self.open_panel_editor_tx(None, Some(tx));
    }

    pub fn open_edit_panel_editor_tx(&mut self, panel_id: &str, tx: &mut Tx) {
        self.open_panel_editor_tx(Some(panel_id), Some(tx));
    }

    pub fn close_panel_editor(&mut self) {
        self.workspace.panel_name_edit.focused = false;
        if self.workspace.panel_editor.take().is_some() {
            self.bump_workspace_ui(false, true);
        }
    }

    pub fn save_panel_editor_tx(&mut self, tx: &mut Tx) {
        let Some(editor) = self.workspace.panel_editor.take() else {
            return;
        };
        self.workspace.panel_name_edit.focused = false;
        let trimmed = self.workspace.panel_name_edit.text.trim();
        let name: String = if trimmed.is_empty() {
            "Custom Panel".to_owned()
        } else {
            trimmed.chars().take(40).collect()
        };
        if let Some(edit_id) = editor.editing_id {
            if let Some(panel) = self
                .workspace
                .config
                .custom_panels
                .iter_mut()
                .find(|p| p.id == edit_id)
            {
                panel.name = name;
                panel.icon = editor.icon;
            }
        } else {
            let existing: Vec<String> = self
                .workspace
                .config
                .custom_panels
                .iter()
                .map(|p| p.id.clone())
                .collect();
            let id = self
                .workspace
                .next_unique_id_avoiding("panel", |cand| existing.iter().any(|e| e == cand));
            self.workspace.config.custom_panels.push(CustomPanelSpec {
                id: id.clone(),
                name,
                icon: editor.icon,
                items: Vec::new(),
            });
            self.workspace.active_panel = ActiveInspectorPanel::Custom(id);
        }
        if self.workspace.edit_mode && !rune::tooling::is_headless() {
            tx.wake_after(Duration::from_millis(8));
        }
        self.commit_ws(true, true, tx);
    }

    pub fn delete_custom_panel_tx(&mut self, panel_id: &str, tx: &mut Tx) {
        let before = self.workspace.config.custom_panels.len();
        self.workspace
            .config
            .custom_panels
            .retain(|p| p.id != panel_id);
        if self.workspace.config.custom_panels.len() == before {
            return;
        }
        self.workspace.drag = None;
        if matches!(&self.workspace.active_panel, ActiveInspectorPanel::Custom(id) if id == panel_id)
        {
            self.workspace.active_panel = ActiveInspectorPanel::BuiltIn(self.active_tab);
        }
        if self
            .workspace
            .panel_editor
            .as_ref()
            .and_then(|e| e.editing_id.as_deref())
            == Some(panel_id)
        {
            self.workspace.panel_editor = None;
            self.workspace.panel_name_edit.focused = false;
        }
        self.commit_ws(true, true, tx);
    }

    pub fn reset_workspace_layout_tx(&mut self, tx: &mut Tx) {
        self.reset_workspace_layout();
        self.commit_ws(true, true, tx);
    }
}
