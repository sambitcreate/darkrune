use super::*;

#[test]
fn locked_defaults_match_style_lab_preset() {
    let cfg = UiAppearanceConfig::default();
    assert_eq!(cfg.theme_mode, ThemeMode::System);
    assert_eq!(cfg.accent, AccentPreset::Graphite);
    assert_eq!(cfg.roundness, CornerRoundness::Round);
    assert_eq!(cfg.card_surface, CardSurface::Shadow);
    assert_eq!(cfg.slider_style, SliderStyle::Capsule);
    assert_eq!(cfg.canvas_mat, CanvasMat::MatchUi);
    assert_eq!(cfg.inspector_nav, InspectorNavStyle::Rail);
    assert_eq!(cfg.ambient_lighting, AmbientLightingMode::Balanced);
    assert_eq!(cfg.ambient_shadows, AmbientShadowMode::Soft);
    for mode in AmbientShadowMode::ALL {
        assert_eq!(AmbientShadowMode::from_slug(mode.slug()), Some(mode));
    }
    assert!(cfg.haptics);
    assert_eq!(cfg.preset_summary(), "Graphite · Round · Shadow · Capsule");
}

#[test]
fn resolve_dark_and_window_color_scheme_matrix() {
    let mut cfg = UiAppearanceConfig::default();
    assert!(cfg.resolve_dark(true));
    assert!(!cfg.resolve_dark(false));
    assert_eq!(cfg.window_color_scheme(), ColorScheme::System);

    cfg.theme_mode = ThemeMode::Light;
    assert!(!cfg.resolve_dark(true));
    assert!(!cfg.resolve_dark(false));
    assert_eq!(cfg.window_color_scheme(), ColorScheme::Light);

    cfg.theme_mode = ThemeMode::Dark;
    assert!(cfg.resolve_dark(true));
    assert!(cfg.resolve_dark(false));
    assert_eq!(cfg.window_color_scheme(), ColorScheme::Dark);
}

#[test]
fn atomic_merge_write_preserves_sibling_keys_and_roundtrips() {
    let dir = std::env::temp_dir().join(format!("darkrune-appearance-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");

    let seed = r#"{
  "enabled": true,
  "port": 37421,
  "allow_live_canvas_edits": false,
  "proof_margin": "exhibition",
  "hot_folder_style": "warm_film",
  "auto_adjust": {"tools":["wb","exposure"],"levels_clip_bps":15},
  "ai_models": {"engine":"sam3","nested":{"appearance":"ignored"}},
  "shortcuts": {
    "loupe": "z"
  }
}
"#;
    std::fs::write(&path, seed).unwrap();

    let custom = UiAppearanceConfig {
        theme_mode: ThemeMode::Light,
        accent: AccentPreset::Cobalt,
        app_icon: AppIconVariant::ViridianPersimmon,
        roundness: CornerRoundness::Slight,
        card_surface: CardSurface::Outline,
        slider_style: SliderStyle::Paddle,
        canvas_mat: CanvasMat::Neutral18,
        inspector_nav: InspectorNavStyle::Tabs,
        ambient_lighting: AmbientLightingMode::Studio,
        ambient_shadows: AmbientShadowMode::Off,
        haptics: false,
    };
    custom.save_to(&path).expect("atomic merge save");

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"port\": 37421"));
    assert!(text.contains("\"proof_margin\": \"exhibition\""));
    assert!(
        text.contains("\"auto_adjust\": {\"tools\":[\"wb\",\"exposure\"],\"levels_clip_bps\":15}")
    );
    assert!(
        text.contains(
            "\"ai_models\": {\"engine\":\"sam3\",\"nested\":{\"appearance\":\"ignored\"}}"
        )
    );
    assert!(text.contains("\"loupe\": \"z\""));

    let loaded = UiAppearanceConfig::load_from(&path);
    assert_eq!(loaded, custom);

    // Second save updates existing "appearance" in place without duplicating keys.
    let updated = UiAppearanceConfig {
        theme_mode: ThemeMode::Dark,
        accent: AccentPreset::Vermilion,
        slider_style: SliderStyle::ThinRing,
        haptics: true,
        ..custom
    };
    updated.save_to(&path).expect("second merge save");
    let text2 = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text2.matches("\"theme_mode\"").count(), 1);
    assert!(text2.contains("\"port\": 37421"));
    assert!(text2.contains("\"loupe\": \"z\""));
    assert_eq!(UiAppearanceConfig::load_from(&path), updated);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_missing_and_partial_json_fallback_gracefully() {
    let missing = std::env::temp_dir().join("darkrune-nonexistent-settings-xyz.json");
    assert_eq!(
        UiAppearanceConfig::load_from(&missing),
        UiAppearanceConfig::default()
    );

    assert_eq!(
        UiAppearanceConfig::from_settings_json("not json {{{"),
        UiAppearanceConfig::default()
    );
    assert_eq!(
        UiAppearanceConfig::from_settings_json(r#"{"appearance": "corrupt"}"#),
        UiAppearanceConfig::default()
    );

    let partial =
        r#"{"appearance": {"theme_mode": "light", "accent": "unknown", "haptics": false}}"#;
    let parsed = UiAppearanceConfig::from_settings_json(partial);
    assert_eq!(parsed.theme_mode, ThemeMode::Light);
    assert_eq!(parsed.accent, AccentPreset::Graphite);
    assert_eq!(parsed.roundness, CornerRoundness::Round);
    assert!(!parsed.haptics);

    // Nested "appearance" key must NOT be mistaken for top-level appearance.
    let nested_only = r#"{"other": {"appearance": {"theme_mode": "light"}}}"#;
    assert_eq!(
        UiAppearanceConfig::from_settings_json(nested_only),
        UiAppearanceConfig::default()
    );
}

#[test]
fn appearance_and_resolved_dark_invalidate_all_five_region_keys() {
    use crate::state::AppState;
    use crate::tokens::studio_theme;
    use crate::tokens::{self, size};
    use crate::ui::{
        AccentPreset, AmbientLightingMode, AmbientShadowMode, CanvasMat, CardSurface,
        CornerRoundness, InspectorNavStyle, SliderStyle, ThemeMode,
    };
    use rune::ChromeInsets;

    #[allow(clippy::field_reassign_with_default)]
    let insets = {
        let mut i = ChromeInsets::default();
        i.leading = 78.0;
        i.height = size::TITLEBAR_H;
        i
    };

    let snapshot_keys = |s: &AppState| {
        [
            ("toolbar_region_key", s.toolbar_region_key(insets)),
            ("status_region_key", s.status_region_key()),
            ("filmstrip_region_key", s.filmstrip_region_key()),
            (
                "inspector_controls_region_key",
                s.inspector_controls_region_key(),
            ),
            ("inspector_region_key", s.inspector_region_key()),
        ]
    };

    tokens::set_active_theme(studio_theme(UiAppearanceConfig::default(), true));
    let base = AppState::default();
    let base_keys = snapshot_keys(&base);

    type AppearanceMutation = (&'static str, fn(&mut AppState));
    let mutations: [AppearanceMutation; 11] = [
        ("theme_mode -> Light", |s| {
            s.appearance.theme_mode = ThemeMode::Light;
        }),
        ("accent -> Cobalt", |s| {
            s.appearance.accent = AccentPreset::Cobalt;
        }),
        ("app_icon -> CharcoalAmber", |s| {
            s.appearance.app_icon = AppIconVariant::CharcoalAmber;
        }),
        ("roundness -> Sharp", |s| {
            s.appearance.roundness = CornerRoundness::Sharp;
        }),
        ("card_surface -> Outline", |s| {
            s.appearance.card_surface = CardSurface::Outline;
        }),
        ("slider_style -> Paddle", |s| {
            s.appearance.slider_style = SliderStyle::Paddle;
        }),
        ("canvas_mat -> Neutral18", |s| {
            s.appearance.canvas_mat = CanvasMat::Neutral18;
        }),
        ("inspector_nav -> Tabs", |s| {
            s.appearance.inspector_nav = InspectorNavStyle::Tabs;
        }),
        ("ambient_lighting -> Studio", |s| {
            s.appearance.ambient_lighting = AmbientLightingMode::Studio;
        }),
        ("ambient_shadows -> Off", |s| {
            s.appearance.ambient_shadows = AmbientShadowMode::Off;
        }),
        ("haptics -> false", |s| {
            s.appearance.haptics = false;
        }),
    ];

    for (label, mutate) in mutations {
        let mut mutated = AppState::default();
        mutate(&mut mutated);
        let next_keys = snapshot_keys(&mutated);
        for ((name, before), (_, after)) in base_keys.iter().zip(next_keys.iter()) {
            assert_ne!(
                before, after,
                "{name} failed to invalidate on appearance mutation: {label}"
            );
        }
    }

    // Flipping active OS dark/light state via `tokens::set_active_theme` must invalidate all 5 keys.
    tokens::set_active_theme(studio_theme(UiAppearanceConfig::default(), false));
    let light_keys = snapshot_keys(&base);
    tokens::set_active_theme(studio_theme(UiAppearanceConfig::default(), true));
    for ((name, before), (_, after)) in base_keys.iter().zip(light_keys.iter()) {
        assert_ne!(
            before, after,
            "{name} failed to invalidate on resolved system dark -> light flip"
        );
    }
}
