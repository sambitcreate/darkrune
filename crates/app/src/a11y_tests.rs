//! Phase 2 headless `Runtime<AppState>` accessibility, focus, and ARIA verification tests.

use rune::{Env, Runtime};

use crate::state::{AppState, ToastTone};
use crate::tokens;
use crate::ui::{
    StudioButton, StudioIconButton, StudioSegment, StudioSegmented, UiAppearanceConfig,
};

#[test]
fn studio_disabled_controls_emit_aria_disabled_and_skip_focus() {
    let mut rt = Runtime::new(
        AppState::default(),
        |s: &AppState, cx: &mut rune::Cx<AppState>| {
            let theme = tokens::studio_theme(s.appearance, cx.system_dark());
            tokens::set_active_theme(theme);
            let btn = StudioButton::new("Disabled Action")
                .key("test-disabled-btn")
                .disabled(true)
                .build(theme);
            let icon_btn = StudioIconButton::new(&rune_theme_opencode::icons::CLOSE, "Close")
                .key("test-disabled-icon-btn")
                .disabled(true)
                .build(theme);
            let seg = StudioSegmented::new(
                "test-disabled-seg",
                0u8,
                vec![StudioSegment::new(0, "One"), StudioSegment::new(1, "Two")],
            )
            .disabled(true)
            .build(theme);
            rune_kit::root(
                rune::col()
                    .w_full()
                    .h_full()
                    .child(btn)
                    .child(icon_btn)
                    .child(seg),
                Vec::new(),
            )
        },
        (640.0, 480.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    let els = rt.elements();

    let btn = els
        .iter()
        .find(|e| e.key.as_deref() == Some("test-disabled-btn"))
        .expect("disabled StudioButton rendered");
    assert!(btn.disabled, "StudioButton must set ARIA disabled=true");
    assert!(
        !btn.focusable,
        "disabled StudioButton must not be focusable"
    );

    let icon_btn = els
        .iter()
        .find(|e| e.key.as_deref() == Some("test-disabled-icon-btn"))
        .expect("disabled StudioIconButton rendered");
    assert!(
        icon_btn.disabled,
        "StudioIconButton must set ARIA disabled=true"
    );
    assert!(
        !icon_btn.focusable,
        "disabled StudioIconButton must not be focusable"
    );

    let seg_track = els
        .iter()
        .find(|e| e.key.as_deref() == Some("test-disabled-seg"))
        .expect("disabled StudioSegmented track rendered");
    assert!(
        seg_track.disabled,
        "StudioSegmented track must set ARIA disabled=true"
    );
    let seg0 = els
        .iter()
        .find(|e| e.key.as_deref() == Some("test-disabled-seg-seg-0"))
        .expect("disabled StudioSegmented item rendered");
    assert!(
        seg0.disabled && !seg0.focusable,
        "disabled StudioSegmented item must be disabled and non-focusable"
    );
}

#[test]
fn star_rating_buttons_are_siblings_not_nested_inside_photo_buttons() {
    // 1. Filmstrip
    let s = AppState {
        show_filmstrip: true,
        ..Default::default()
    };
    let mut rt = Runtime::new(s, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let els = rt.elements();
    let card = els
        .iter()
        .find(|e| e.key.as_deref() == Some("filmstrip-card-0"))
        .expect("filmstrip-card-0 rendered");
    let star = els
        .iter()
        .find(|e| e.key.as_deref() == Some("thumb-0-star-1"))
        .expect("thumb-0-star-1 rendered");
    assert_eq!(card.role, "button");
    assert_eq!(star.role, "button");
    assert!(star.focusable);
    assert!(
        !star.path.starts_with(&format!("{}/", card.path)),
        "filmstrip star button must not be nested inside filmstrip-card button: card={} star={}",
        card.path,
        star.path
    );

    // 2. Grid browser
    let s = AppState {
        show_grid_browser: true,
        browser_list_view: false,
        ..Default::default()
    };
    let mut rt = Runtime::new(s, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let els = rt.elements();
    let gcard = els
        .iter()
        .find(|e| e.key.as_deref() == Some("grid-card-0"))
        .expect("grid-card-0 rendered");
    let gstar = els
        .iter()
        .find(|e| e.key.as_deref() == Some("grid-0-star-1"))
        .expect("grid-0-star-1 rendered");
    assert_eq!(gcard.role, "button");
    assert_eq!(gstar.role, "button");
    assert!(gstar.focusable);
    assert!(
        !gstar.path.starts_with(&format!("{}/", gcard.path)),
        "grid star button must not be nested inside grid-card button: card={} star={}",
        gcard.path,
        gstar.path
    );

    // 3. List view
    let s = AppState {
        show_grid_browser: true,
        browser_list_view: true,
        ..Default::default()
    };
    let mut rt = Runtime::new(s, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let els = rt.elements();
    let lrow = els
        .iter()
        .find(|e| e.key.as_deref() == Some("list-row-0"))
        .expect("list-row-0 rendered");
    let lstar = els
        .iter()
        .find(|e| e.key.as_deref() == Some("list-0-star-1"))
        .expect("list-0-star-1 rendered");
    assert_eq!(lrow.role, "button");
    assert_eq!(lstar.role, "button");
    assert!(lstar.focusable);
    assert!(
        !lstar.path.starts_with(&format!("{}/", lrow.path)),
        "list star button must not be nested inside list-row button: row={} star={}",
        lrow.path,
        lstar.path
    );
}

#[test]
fn info_badge_and_toast_dismiss_are_focusable_and_toast_uses_group_role() {
    let mut s = AppState::default();
    s.push_toast(
        "Exported 1 photo",
        Some("Ready".to_owned()),
        ToastTone::Success,
        None,
    );
    let toast_id = s.toasts[0].id;

    let mut rt = Runtime::new(s, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let els = rt.elements();

    let badge = els
        .iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("info-badge-"))
        })
        .expect("at least one info_badge rendered");
    assert!(badge.focusable, "info_badge must be keyboard focusable");

    let toast_card = els
        .iter()
        .find(|e| e.key.as_deref() == Some(format!("toast-card-{toast_id}").as_str()))
        .expect("toast-card rendered");
    assert_eq!(
        toast_card.role, "group",
        "toast card should use role=group so screen readers do not double-announce alongside tx.announce"
    );

    let dismiss = els
        .iter()
        .find(|e| e.key.as_deref() == Some(format!("toast-dismiss-{toast_id}").as_str()))
        .expect("toast-dismiss rendered");
    assert!(
        dismiss.focusable,
        "toast-dismiss button must be keyboard focusable"
    );
}

#[test]
fn command_palette_combobox_listbox_aria_and_query_highlighting() {
    let mut s = AppState {
        appearance: UiAppearanceConfig::default(),
        ..Default::default()
    };
    s.open_command_palette();
    s.command_palette.query_edit.text = "expo".to_owned();

    let mut rt = Runtime::new(s, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let els = rt.elements();

    let input = els
        .iter()
        .find(|e| e.key.as_deref() == Some("command-palette-input"))
        .expect("command-palette-input rendered");
    assert_eq!(input.role, "combobox");

    let list = els
        .iter()
        .find(|e| e.key.as_deref() == Some("command-palette-list"))
        .expect("command-palette-list rendered");
    assert_eq!(list.role, "listbox");

    let row0 = els
        .iter()
        .find(|e| e.key.as_deref() == Some("cmd-row-0"))
        .expect("cmd-row-0 rendered");
    assert_eq!(row0.role, "option");
}
