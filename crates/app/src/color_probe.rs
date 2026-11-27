//! Color probe CMYK readout mode (naive full-GCR sRGB → CMYK, see `rune_editor_core::cmyk`).

use rune::{Cursor, El, row, text};
use rune_editor_core::cmyk::{format_cmyk, srgb_to_cmyk_percent};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::ty;

/// `CMYK C0 M18 Y32 K22` label for an 8-bit sRGB probe sample.
pub fn cmyk_label(rgb8: [u8; 3]) -> String {
    let srgb = rgb8.map(|v| f32::from(v) / 255.0);
    format!("CMYK {}", format_cmyk(srgb_to_cmyk_percent(srgb)))
}

/// Idle-footer toggle between `RGB · HSL · Lab` and `RGB · CMYK` readouts.
pub fn readout_mode_toggle(s: &AppState, k: &Kit) -> El {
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
        .cursor(Cursor::Pointer)
        .child(text(label).font(ty::mono_micro(k)).color(k.c.text_faint))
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
