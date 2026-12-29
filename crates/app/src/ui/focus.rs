//! Shared keyboard focus ring helpers (`FocusExt`) for Darkrune (`opencode-rune` parity).
//!
//! - **Outside (`focus_default`):** `2pt` ring offset `+2pt` outside controls with surrounding room.
//! - **Inside (`focus_inset`):** `2pt` ring offset `-2pt` inside clipped/flush controls (rail tiles,
//!   segmented items, popover menu rows, filmstrip/list rows) so the ring is never clipped by a
//!   parent container or painted over an adjacent sibling.

use rune::{Color, El};

use crate::tokens::border;
use crate::ui::theme::StudioTheme;

/// Focus ring stroke width in points.
pub const WIDTH: f32 = border::FOCUS_RING;
/// Outside focus ring offset in points.
pub const OFFSET: f32 = 2.0;
/// Inside (inset) focus ring offset in points.
pub const INSET: f32 = -2.0;

/// Focus ring color for `theme`.
#[inline]
pub fn color(theme: &StudioTheme) -> Color {
    theme.kit.c.border_focus
}

/// Shared keyboard focus ring builder extension on [`El`].
pub trait FocusExt {
    /// Draws a `2pt` keyboard focus ring `2pt` outside the element.
    #[allow(dead_code)]
    fn focus_default(self, theme: &StudioTheme) -> Self;
    /// Draws a `2pt` keyboard focus ring `2pt` inside the element's edge.
    fn focus_inset(self, theme: &StudioTheme) -> Self;
}

impl FocusExt for El {
    #[inline]
    fn focus_default(self, theme: &StudioTheme) -> Self {
        self.focus_ring(WIDTH, OFFSET, color(theme))
    }

    #[inline]
    fn focus_inset(self, theme: &StudioTheme) -> Self {
        self.focus_ring(WIDTH, INSET, color(theme))
    }
}
