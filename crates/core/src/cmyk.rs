//! CMYK color readout for the color probe (GUI histogram probe, `dr inspect --sample`, MCP
//! `darkrune_interop` `color_readout`).
//!
//! This is a **device-independent, naive full-GCR** conversion from display sRGB — not an ICC
//! press profile. It is a quick "how much ink-ish" readout for photographers, matching the
//! classic formula used by most editors' non-colour-managed CMYK readouts:
//!
//! ```text
//! K = 1 − max(R′, G′, B′)                (100% grey component replacement)
//! C = (1 − R′ − K) / (1 − K)             (0 when K = 1)
//! M = (1 − G′ − K) / (1 − K)
//! Y = (1 − B′ − K) / (1 − K)
//! ```
//!
//! where `R′G′B′` are gamma-encoded sRGB values in `0..=1`. Results are percentages `0..=100`.

/// Converts gamma-encoded sRGB (`0..=1`, non-finite → 0, clamped) into CMYK percentages.
pub fn srgb_to_cmyk_percent(srgb: [f32; 3]) -> [f32; 4] {
    let c = srgb.map(|v| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let k = 1.0 - c[0].max(c[1]).max(c[2]);
    if k >= 1.0 - 1e-6 {
        return [0.0, 0.0, 0.0, 100.0];
    }
    let inv = 1.0 / (1.0 - k);
    [
        ((1.0 - c[0] - k) * inv * 100.0).clamp(0.0, 100.0),
        ((1.0 - c[1] - k) * inv * 100.0).clamp(0.0, 100.0),
        ((1.0 - c[2] - k) * inv * 100.0).clamp(0.0, 100.0),
        (k * 100.0).clamp(0.0, 100.0),
    ]
}

/// Compact `C 12 M 34 Y 56 K 7` label.
pub fn format_cmyk(cmyk: [f32; 4]) -> String {
    format!(
        "C{:.0} M{:.0} Y{:.0} K{:.0}",
        cmyk[0], cmyk[1], cmyk[2], cmyk[3]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.05)
    }

    #[test]
    fn primaries_neutrals_and_guards() {
        assert!(close(
            srgb_to_cmyk_percent([1.0, 1.0, 1.0]),
            [0.0, 0.0, 0.0, 0.0]
        ));
        assert!(close(
            srgb_to_cmyk_percent([0.0, 0.0, 0.0]),
            [0.0, 0.0, 0.0, 100.0]
        ));
        assert!(close(
            srgb_to_cmyk_percent([1.0, 0.0, 0.0]),
            [0.0, 100.0, 100.0, 0.0]
        ));
        assert!(close(
            srgb_to_cmyk_percent([0.0, 1.0, 1.0]),
            [100.0, 0.0, 0.0, 0.0]
        ));
        // Mid grey is pure K under full GCR.
        assert!(close(
            srgb_to_cmyk_percent([0.5, 0.5, 0.5]),
            [0.0, 0.0, 0.0, 50.0]
        ));
        // 198,162,134 skin tone.
        let skin = srgb_to_cmyk_percent([198.0 / 255.0, 162.0 / 255.0, 134.0 / 255.0]);
        assert!(close(skin, [0.0, 18.18, 32.32, 22.35]), "{skin:?}");
        assert_eq!(
            srgb_to_cmyk_percent([f32::NAN, 2.0, -1.0]),
            srgb_to_cmyk_percent([0.0, 1.0, 0.0])
        );
        assert_eq!(format_cmyk([0.0, 18.2, 32.3, 22.4]), "C0 M18 Y32 K22");
    }
}
