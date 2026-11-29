//! Standardized darkroom scroll containers (`opencode-rune` parity).
//!
//! Provides unified vertical and horizontal scroll viewports with overlay `ScrollBarStyle::scroll_view`
//! thumbs, smooth `.scroll_edge_fade(...)` edges, and `tx.live_only()` layout observation so
//! scrolling never triggers unnecessary view rebuilds.

use rune::{El, ScrollSpec, col, row};
use rune_kit::{Kit, ScrollBar as _, ScrollBarStyle};

use crate::state::AppState;
use crate::tokens::size;

/// Vertical scroll container with OpenCode overlay thumb and standard `Studio Airy` edge fade.
pub fn darkroom_vscroll(key: impl Into<String>, k: &Kit, content: El) -> El {
    darkroom_vscroll_fade(key, k, size::SCROLL_FADE, content)
}

/// Vertical scroll container with custom edge-fade width in points.
pub fn darkroom_vscroll_fade(key: impl Into<String>, k: &Kit, fade_pts: f32, content: El) -> El {
    let mut viewport = col()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .on_layout_tx(|_: &mut AppState, _, tx| tx.live_only())
        .child(content);
    if fade_pts > 0.0 {
        viewport = viewport.scroll_edge_fade(fade_pts);
    }
    viewport.scroll_bar_styled(ScrollBarStyle::scroll_view(k))
}

/// Horizontal scroll container with OpenCode horizontal overlay thumb and standard edge fade.
#[allow(dead_code)]
pub fn darkroom_hscroll(key: impl Into<String>, k: &Kit, content: El) -> El {
    darkroom_hscroll_fade(key, k, size::SCROLL_FADE, content)
}

/// Horizontal scroll container with custom edge-fade width in points.
#[allow(dead_code)]
pub fn darkroom_hscroll_fade(key: impl Into<String>, k: &Kit, fade_pts: f32, content: El) -> El {
    let mut viewport = row()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll_x()
        .on_layout_tx(|_: &mut AppState, _, tx| tx.live_only())
        .child(content);
    if fade_pts > 0.0 {
        viewport = viewport.scroll_edge_fade(fade_pts);
    }
    viewport.scroll_bar_styled(ScrollBarStyle::scroll_view(k).horizontal())
}
