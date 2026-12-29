//! Reusable Custom Studio UI Elements library for Darkrune.
//!
//! Provides persistent dual Light/Dark appearance config, cached `StudioTheme`,
//! and tactile 120 Hz Rune components used uniformly across Settings and Darkroom.

pub mod appearance;
pub mod button;
pub mod card;
pub mod focus;
pub mod lighting;
pub mod rail;
pub mod segmented;
pub mod slider;
pub mod spectral_slider;
pub mod switch;
pub mod theme;

pub use appearance::{
    AccentPreset, AmbientLightingMode, AmbientShadowMode, CanvasMat, CardSurface, CornerRoundness,
    InspectorNavStyle, SliderStyle, ThemeMode, UiAppearanceConfig,
};
pub use button::{
    ICON_MOON, ICON_SUN, StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant,
    StudioIconButton, StudioKeycap,
};
#[allow(unused_imports)]
pub use card::{
    ICON_ARROW_DOWN, ICON_ARROW_UP, ICON_DRAG_GRIP, ICON_EDIT_PENCIL, ICON_MINUS, ICON_PLUS,
    collapsible_studio_card, editable_tool_card, studio_card, studio_card_padded,
    studio_disclosure_row, studio_hairline, studio_text_field, studio_text_field_compact,
    studio_v_divider,
};
#[allow(unused_imports)]
pub use focus::FocusExt;
pub use rail::{HoverActionRow, RailItem, VERTICAL_RAIL_W, VerticalIconRail};
pub use segmented::{StudioSegment, StudioSegmented};
pub use slider::StudioSlider;
pub use spectral_slider::{EyeOpacitySlider, SpectralSlider};
pub use switch::{AccentSwatchPicker, StudioSwitch};
pub use theme::StudioTheme;
