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

    // Verify UTF-8 safe query-match ColorSpan generation across substring, fuzzy, and multi-byte text.
    let accent = rune::Color::WHITE;
    assert!(
        crate::command_palette::query_match_color_spans("Exposure", "", accent).is_none(),
        "empty query should produce no spans"
    );
    let sub = crate::command_palette::query_match_color_spans("Exposure & Tone", "EXPO", accent)
        .expect("case-insensitive substring match");
    assert_eq!(sub.len(), 1);
    assert_eq!((sub[0].start, sub[0].end), (0, 4));

    let utf8 = crate::command_palette::query_match_color_spans("Light — Exposure", "exp", accent)
        .expect("substring match after multi-byte em-dash");
    assert_eq!(utf8.len(), 1);
    assert_eq!(
        &"Light — Exposure"[utf8[0].start as usize..utf8[0].end as usize],
        "Exp"
    );

    let fuzzy = crate::command_palette::query_match_color_spans("Split Compare", "sc", accent)
        .expect("ordered fuzzy subsequence match");
    assert_eq!(fuzzy.len(), 2);
    assert_eq!((fuzzy[0].start, fuzzy[0].end), (0, 1));
    assert_eq!((fuzzy[1].start, fuzzy[1].end), (6, 7));

    assert!(
        crate::command_palette::query_match_color_spans("Exposure", "zzz", accent).is_none(),
        "non-matching query should return None"
    );
}

#[test]
fn list_view_trailing_columns_select_photo_and_stars_rate_independently() {
    let s = AppState {
        show_grid_browser: true,
        browser_list_view: true,
        ..Default::default()
    };
    let mut rt = Runtime::new(s, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
    rt.frame(0.0);

    let els = rt.elements();
    let row1 = els
        .iter()
        .find(|e| e.key.as_deref() == Some("list-row-1"))
        .expect("list-row-1 rendered");
    let star3 = els
        .iter()
        .find(|e| e.key.as_deref() == Some("list-1-star-3"))
        .expect("list-1-star-3 rendered");
    // Full-bleed row button must span nearly the full window width (covering Flag/Tag/Edits).
    assert!(
        row1.rect[2] > 900.0,
        "list-row-1 must cover trailing columns, got width {}",
        row1.rect[2]
    );

    // Clicking the far-right trailing column (Edits/Flag) must select catalog index 1.
    let trailing_x = row1.rect[0] + row1.rect[2] - 24.0;
    let trailing_y = row1.rect[1] + row1.rect[3] * 0.5;
    rt.pointer_move(trailing_x, trailing_y);
    rt.pointer_down(trailing_x, trailing_y);
    rt.pointer_up(trailing_x, trailing_y);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.catalog.active_index,
        Some(1),
        "clicking trailing column of list-row-1 must select photo 1"
    );

    // Clicking star 3 on row 1 must rate photo 1 without nesting issues.
    let star_x = star3.rect[0] + star3.rect[2] * 0.5;
    let star_y = star3.rect[1] + star3.rect[3] * 0.5;
    rt.pointer_move(star_x, star_y);
    rt.pointer_down(star_x, star_y);
    rt.pointer_up(star_x, star_y);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.catalog.entries[1].meta.rating, 3,
        "clicking list-1-star-3 must set rating to 3"
    );
}
