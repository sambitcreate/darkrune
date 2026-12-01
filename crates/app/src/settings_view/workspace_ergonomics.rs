//! Settings → Appearance & UI `Workspace & Ergonomics` card:
//! Inspector Position (`Left` | `Right`), Pin Histogram, Customize Workspace CTA,
//! Photo Canvas Mat, Ambient Image Lighting, Inspector Navigation, and Haptics.

use darkrune_core::InspectorSide;
use rune::{El, col, el, row, text};

use crate::state::AppState;
use crate::tokens::{space, ty};
use crate::ui::{
    AmbientLightingMode, AmbientShadowMode, CanvasMat, InspectorNavStyle, StudioButton,
    StudioButtonVariant, StudioSegment, StudioSegmented, StudioSwitch, StudioTheme,
    studio_hairline,
};

use super::settings_card;

pub(super) fn ergonomics_card(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;

    let side_seg = StudioSegmented::new(
        "settings-seg-inspector-side",
        s.workspace.config.inspector_side,
        vec![
            StudioSegment::new(InspectorSide::Left, InspectorSide::Left.label()),
            StudioSegment::new(InspectorSide::Right, InspectorSide::Right.label()),
        ],
    )
    .compact(true)
    .aria_label("Inspector position")
    .full_width(true)
    .on_select(|s, side, tx| s.set_inspector_side_tx(side, tx))
    .build(theme);

    let pin_hist_sw = StudioSwitch::new(
        "settings-switch-pin-histogram",
        "Pin Histogram",
        s.workspace.config.pin_histogram,
    )
    .help("Keep the RGB histogram pinned above scrolling develop cards")
    .on_toggle(|s, tx| s.set_pin_histogram_tx(!s.workspace.config.pin_histogram, tx))
    .build(theme);

    let solo_mode_sw = StudioSwitch::new(
        "settings-switch-solo-mode",
        "Solo Mode (Auto-Collapse Sibling Panels)",
        s.workspace.config.solo_mode,
    )
    .help("Automatically collapse sibling tool cards when expanding a panel in the inspector")
    .on_toggle(|s, tx| s.set_solo_mode_tx(!s.workspace.config.solo_mode, tx))
    .build(theme);

    let edit_ws_btn = StudioButton::new("Edit Workspace…")
        .key("settings-btn-edit-workspace")
        .variant(StudioButtonVariant::PrimaryCta)
        .compact(true)
        .help("Close Settings and rearrange panels, cards, and toolbar items")
        .on_press_tx(|s: &mut AppState, tx| {
            s.set_show_settings_tx(false, tx);
            s.set_workspace_edit_mode_tx(true, tx);
        })
        .build(theme);

    let reset_ws_btn = StudioButton::new("Reset Layout")
        .key("settings-btn-reset-workspace")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .help("Restore Left dock, default cards, and toolbar layout")
        .on_press_tx(|s: &mut AppState, tx| {
            s.reset_workspace_layout_tx(tx);
        })
        .build(theme);

    let mat_seg = StudioSegmented::new(
        "settings-seg-canvas-mat",
        s.appearance.canvas_mat,
        vec![
            StudioSegment::new(CanvasMat::Dark, CanvasMat::Dark.short_label()),
            StudioSegment::new(CanvasMat::Neutral18, CanvasMat::Neutral18.short_label()),
            StudioSegment::new(CanvasMat::MatchUi, CanvasMat::MatchUi.short_label()),
        ],
    )
    .compact(true)
    .aria_label("Photo canvas mat")
    .full_width(true)
    .on_select(|s, v, tx| s.set_canvas_mat_tx(v, tx))
    .build(theme);

    let ambient_seg = StudioSegmented::new(
        "settings-seg-ambient-lighting",
        s.appearance.ambient_lighting,
        vec![
            StudioSegment::new(AmbientLightingMode::Off, AmbientLightingMode::Off.label()),
            StudioSegment::new(
                AmbientLightingMode::Subtle,
                AmbientLightingMode::Subtle.label(),
            ),
            StudioSegment::new(
                AmbientLightingMode::Balanced,
                AmbientLightingMode::Balanced.label(),
            ),
            StudioSegment::new(
                AmbientLightingMode::Studio,
                AmbientLightingMode::Studio.label(),
            ),
        ],
    )
    .compact(true)
    .aria_label("Ambient image lighting")
    .full_width(true)
    .on_select(|s, v, tx| s.set_ambient_lighting_tx(v, tx))
    .build(theme);

    let shadows_enabled = s.appearance.ambient_lighting.is_enabled();
    let shadows_seg = StudioSegmented::new(
        "settings-seg-ambient-shadows",
        s.appearance.ambient_shadows,
        vec![
            StudioSegment::new(AmbientShadowMode::Off, AmbientShadowMode::Off.label()),
            StudioSegment::new(AmbientShadowMode::Soft, AmbientShadowMode::Soft.label()),
            StudioSegment::new(AmbientShadowMode::Deep, AmbientShadowMode::Deep.label()),
        ],
    )
    .compact(true)
    .disabled(!shadows_enabled)
    .aria_label("Ambient shadow depth")
    .full_width(true)
    .on_select(|s, v, tx| s.set_ambient_shadows_tx(v, tx))
    .build(theme);

    let nav_seg = StudioSegmented::new(
        "settings-seg-inspector-nav",
        s.appearance.inspector_nav,
        vec![
            StudioSegment::new(InspectorNavStyle::Rail, InspectorNavStyle::Rail.label()),
            StudioSegment::new(InspectorNavStyle::Tabs, InspectorNavStyle::Tabs.label()),
        ],
    )
    .compact(true)
    .aria_label("Inspector navigation style")
    .full_width(true)
    .on_select(|s, v, tx| s.set_inspector_nav_tx(v, tx))
    .build(theme);

    let haptics_sw = StudioSwitch::new(
        "settings-switch-haptics",
        "Trackpad haptic detents",
        s.appearance.haptics,
    )
    .help("Subtle Force Touch click when scrubbing past 0 or snapping tabs")
    .on_toggle(|s, tx| s.toggle_haptics_tx(tx))
    .build(theme);

    let ergonomics_row = |title: &'static str, subtitle: &'static str, control: El| {
        row()
            .w_full()
            .min_h(34.0)
            .items_center()
            .justify_between()
            .gap(space::CARD_GAP)
            .child(
                col()
                    .gap(space::XXS)
                    .min_w(0.0)
                    .shrink()
                    .child(
                        text(title)
                            .font(ty::control_label_medium(k))
                            .color(theme.ink),
                    )
                    .child(
                        text(subtitle)
                            .font(ty::caption(k))
                            .color(theme.ink_muted)
                            .wrap(),
                    ),
            )
            .child(control)
    };

    settings_card(theme, "settings-appearance-ergonomics")
        .child(
            text("Workspace & Ergonomics")
                .font(ty::section_header(k))
                .color(theme.ink),
        )
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Inspector Position",
            "Dock the develop controls on the left (default) or right side of the photo.",
            el().w(198.0).child(side_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Pin Histogram",
            "Keep the live RGB histogram pinned above scrolling develop cards.",
            pin_hist_sw,
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Solo Mode (Auto-Collapse Sibling Panels)",
            "Keep the inspector calm by collapsing sibling cards whenever you expand another tool.",
            solo_mode_sw,
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Customize Workspace",
            "Reorder tool cards, build custom tool panels, or tailor the toolbar.",
            row()
                .items_center()
                .gap(space::SM)
                .child(edit_ws_btn)
                .child(reset_ws_btn),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Photo Canvas Mat",
            "Match the active Light or Dark theme, or switch to a neutral Dark or 18% Gray proofing surround.",
            el().w(248.0).child(mat_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Ambient Image Lighting",
            "Let the live graded photo emit real-time 2D GI bounce and directional bevel rims onto UI cards as you flip or edit.",
            el().w(284.0).child(ambient_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Ambient Shadows",
            if shadows_enabled {
                "Control cast shadow and contact occlusion depth independently of photo glow and bevel glints."
            } else {
                "Photo light is off — enable Ambient Image Lighting above to cast live UI shadows."
            },
            el().w(214.0).child(shadows_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Inspector Navigation",
            "Choose between a compact vertical icon rail or top sliding tabs.",
            el().w(198.0).child(nav_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Trackpad Haptic Detents",
            "Subtle Force Touch click when scrubbing past 0 or snapping tabs.",
            haptics_sw,
        ))
}
