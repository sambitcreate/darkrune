//! Reusable Custom Studio UI Elements library for Rune Darkroom.
//!
//! Provides persistent dual Light/Dark appearance config, cached `StudioTheme`,
//! and tactile 120 Hz Rune components used uniformly across Settings and Darkroom.

#![allow(dead_code, unused_imports)]

pub mod appearance;
pub mod button;
pub mod card;
pub mod lighting;
pub mod rail;
pub mod scrub_field;
pub mod segmented;
pub mod slider;
pub mod spectral_slider;
pub mod switch;
pub mod theme;

pub use appearance::{
    AccentPreset, AmbientLightingMode, CanvasMat, CardSurface, CornerRoundness, InspectorNavStyle,
    SliderStyle, ThemeMode, UiAppearanceConfig,
};
pub use button::{
    ICON_MOON, ICON_SCRUB_LR, ICON_SUN, StudioBadge, StudioBadgeTone, StudioButton,
    StudioButtonVariant, StudioIconButton, StudioKeycap,
};
pub use card::{
    collapsible_studio_card, studio_card, studio_card_padded, studio_disclosure_row,
    studio_hairline, studio_recessed_box, studio_v_divider,
};
pub use rail::{HoverActionRow, RailItem, VERTICAL_RAIL_W, VerticalIconRail};
pub use scrub_field::{ProofMarginBoxModel, ScrubNumericPill};
pub use segmented::{StudioSegment, StudioSegmented};
pub use slider::{
    SliderCallback, StudioSlider, slider_fine_drag_value, slider_kbd_step, slider_value_from_norm,
};
pub use spectral_slider::{EyeOpacitySlider, SpectralSlider};
pub use switch::{AccentSwatchPicker, StudioSwitch};
pub use theme::{StudioTheme, studio_theme};
