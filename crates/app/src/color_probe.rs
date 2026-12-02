//! Color probe CMYK readout mode (naive full-GCR sRGB → CMYK, see `darkrune_core::cmyk`).

use darkrune_core::cmyk::{format_cmyk, srgb_to_cmyk_percent};
use rune::{El, row, text};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, space, ty};
use crate::ui::lighting::MARK_CONTROL;

/// `CMYK C0 M18 Y32 K22` label for an 8-bit sRGB probe sample.
pub fn cmyk_label(rgb8: [u8; 3]) -> String {
    let srgb = rgb8.map(|v| f32::from(v) / 255.0);
    format!("CMYK {}", format_cmyk(srgb_to_cmyk_percent(srgb)))
}

/// Idle-footer toggle between `RGB · HSL · Lab` and `RGB · CMYK` readouts.
pub fn readout_mode_toggle(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let label = if s.probe_cmyk {
        "RGB · CMYK"
    } else {
        "RGB · HSL · Lab"
    };
    row()
        .key("color-probe-mode")
        .role("button")
        .label("Toggle color probe readout between HSL · Lab and CMYK")
        .help("Click to switch the probe readout (HSL · Lab ↔ CMYK)")
        .focusable(true)
        .px(space::XS)
        .py(1.0)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .hover(theme.recessed_hover)
        .mark(MARK_CONTROL)
        .child(text(label).font(ty::mono_micro(k)).color(theme.ink_faint))
        .on_press(|s: &mut AppState| s.probe_cmyk = !s.probe_cmyk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmyk_label_formats_probe_sample() {
        assert_eq!(cmyk_label([198, 162, 134]), "CMYK C0 M18 Y32 K22");
        assert_eq!(cmyk_label([0, 0, 0]), "CMYK C0 M0 Y0 K100");
    }
}
