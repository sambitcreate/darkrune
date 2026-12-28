//! GUI hooks for soft proofing (Capture One View → Proof Profile, 2026-11 parity wave 2).
//!
//! Proofing is transient viewer state on [`darkrune_core::ViewportCamera::soft_proof`]; the
//! GPU applies it as the final `apply_soft_proof` stage in `develop.wgsl` and it never touches
//! the recipe, sidecars or exports. Turning it on defaults the proof space to the current export
//! recipe's output colour space.

use darkrune_core::soft_proof::ProofProfile;
use darkrune_decode::ExportColorSpace;
use rune::{El, MenuItem, Tx, row, text};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{size, space, ty};

/// Proof space matching an export colour space.
pub fn proof_for_export_space(cs: ExportColorSpace) -> ProofProfile {
    match cs {
        ExportColorSpace::Srgb => ProofProfile::Srgb,
        ExportColorSpace::DisplayP3 => ProofProfile::DisplayP3,
        ExportColorSpace::AdobeRgb => ProofProfile::AdobeRgb,
    }
}

/// Next proof space in the picker cycle (skips `Off`).
pub fn next_proof_profile(p: ProofProfile) -> ProofProfile {
    match p {
        ProofProfile::Off | ProofProfile::Cmyk => ProofProfile::Srgb,
        ProofProfile::Srgb => ProofProfile::DisplayP3,
        ProofProfile::DisplayP3 => ProofProfile::AdobeRgb,
        ProofProfile::AdobeRgb => ProofProfile::Cmyk,
    }
}

impl AppState {
    /// Toggles soft proofing; enabling picks the export recipe's colour space.
    pub fn toggle_soft_proof_tx(&mut self, tx: &mut Tx) {
        let next = if self.camera.soft_proof.is_active() {
            ProofProfile::Off
        } else {
            proof_for_export_space(self.export_color_space)
        };
        self.set_proof_profile_tx(next, tx);
    }

    /// Sets the proof space (`Off` disables proofing).
    pub fn set_proof_profile_tx(&mut self, profile: ProofProfile, tx: &mut Tx) {
        self.camera.soft_proof.profile = profile;
        self.status_message = Some(if profile == ProofProfile::Off {
            "Soft Proof OFF".to_owned()
        } else {
            format!("Soft Proof: {} (viewer only)", profile.label())
        });
        self.sync_window_state(tx);
    }

    /// Advances the proof-space picker (enables proofing when off).
    pub fn cycle_proof_profile_tx(&mut self, tx: &mut Tx) {
        let next = next_proof_profile(self.camera.soft_proof.profile);
        self.set_proof_profile_tx(next, tx);
    }

    /// Toggles the gamut warning overlay (enables proofing when off).
    pub fn toggle_gamut_warning_tx(&mut self, tx: &mut Tx) {
        let on = !self.camera.soft_proof.gamut_warning;
        self.camera.soft_proof.gamut_warning = on;
        if on && !self.camera.soft_proof.is_active() {
            self.camera.soft_proof.profile = proof_for_export_space(self.export_color_space);
        }
        self.status_message = Some(if on {
            format!(
                "Gamut Warning ON ({})",
                self.camera.soft_proof.profile.label()
            )
        } else {
            "Gamut Warning OFF".to_owned()
        });
        self.sync_window_state(tx);
    }

    /// HUD label for the active proof (`None` when off).
    pub fn proof_hud_label(&self) -> Option<&'static str> {
        let p = self.camera.soft_proof;
        let w = p.gamut_warning;
        Some(match p.profile {
            ProofProfile::Off => return None,
            ProofProfile::Srgb if w => "PROOF sRGB · GAMUT",
            ProofProfile::Srgb => "PROOF sRGB",
            ProofProfile::DisplayP3 if w => "PROOF P3 · GAMUT",
            ProofProfile::DisplayP3 => "PROOF P3",
            ProofProfile::AdobeRgb if w => "PROOF ADOBE RGB · GAMUT",
            ProofProfile::AdobeRgb => "PROOF ADOBE RGB",
            ProofProfile::Cmyk if w => "PROOF CMYK · GAMUT",
            ProofProfile::Cmyk => "PROOF CMYK",
        })
    }
}

/// Native View → Proof Profile submenu (Soft Proof toggle, proof spaces, Gamut Warning).
pub fn proof_profile_menu(s: &AppState) -> MenuItem<AppState> {
    let proof = s.camera.soft_proof;
    let mut items = vec![
        MenuItem::new("Soft Proof", |s: &mut AppState, tx| {
            s.toggle_soft_proof_tx(tx)
        })
        .id("view-soft-proof")
        .checked(proof.is_active()),
        MenuItem::separator(),
    ];
    let entry = |id: &'static str, profile: ProofProfile, action: fn(&mut AppState, &mut Tx)| {
        MenuItem::new(profile.label(), action)
            .id(id)
            .checked(proof.profile == profile)
    };
    items.push(entry("view-proof-srgb", ProofProfile::Srgb, |s, tx| {
        s.set_proof_profile_tx(ProofProfile::Srgb, tx)
    }));
    items.push(entry("view-proof-p3", ProofProfile::DisplayP3, |s, tx| {
        s.set_proof_profile_tx(ProofProfile::DisplayP3, tx)
    }));
    items.push(entry(
        "view-proof-adobe",
        ProofProfile::AdobeRgb,
        |s, tx| s.set_proof_profile_tx(ProofProfile::AdobeRgb, tx),
    ));
    items.push(entry("view-proof-cmyk", ProofProfile::Cmyk, |s, tx| {
        s.set_proof_profile_tx(ProofProfile::Cmyk, tx)
    }));
    items.push(MenuItem::separator());
    items.push(
        MenuItem::new("Gamut Warning", |s: &mut AppState, tx| {
            s.toggle_gamut_warning_tx(tx)
        })
        .id("view-gamut-warning")
        .checked(proof.gamut_warning),
    );
    MenuItem::submenu("Proof Profile", items)
        .id("view-proof-profile-submenu")
        .menu("View")
}

/// "Proof Space" picker row for the Overlays popover (cycles sRGB → P3 → Adobe RGB → CMYK).
pub fn proof_space_row(s: &AppState, k: &Kit) -> El {
    let theme = crate::tokens::active_theme();
    let p = s.camera.soft_proof.profile;
    let value = if p == ProofProfile::Off {
        proof_for_export_space(s.export_color_space)
            .label()
            .to_owned()
    } else {
        p.label().to_owned()
    };
    row()
        .key("ov-proof-space")
        .role("button")
        .label("Proof space")
        .help("Click to cycle soft-proof ICC profile (sRGB, Display P3, Adobe RGB, CMYK)")
        .focusable(true)
        .press_scale(0.99)
        .w_full()
        .items_center()
        .justify_between()
        .px(space::SM)
        .h(28.0)
        .radius(theme.pill_radius)
        .continuous_corners()
        .hover(theme.recessed_hover)
        .mark(crate::ui::lighting::MARK_CONTROL)
        .child(
            text("Proof Space")
                .font(ty::control_label(k))
                .color(theme.ink_muted),
        )
        .child(
            row()
                .items_center()
                .gap(space::XS)
                .child(
                    text(value)
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
                .child(
                    rune::icon(&rune_theme_opencode::icons::CHEVRON_RIGHT, size::ICON_XS)
                        .color(theme.ink_faint)
                        .a11y_hidden(),
                ),
        )
        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.cycle_proof_profile_tx(tx))
}

/// `--scene soft-proof`: CMYK proof + gamut warning with the Overlays popover open.
pub fn scene_soft_proof(s: &mut AppState) {
    s.recipe.saturation = 0.45;
    s.recipe.vibrance = 0.30;
    s.camera.soft_proof.profile = ProofProfile::Cmyk;
    s.camera.soft_proof.gamut_warning = true;
    s.overlays_popover_open = true;
    s.status_message = Some("Soft Proof: CMYK (naive print) + Gamut Warning".to_owned());
    s.recompute_histogram();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_cycle_and_export_default() {
        let mut p = ProofProfile::Off;
        let mut seen = Vec::new();
        for _ in 0..4 {
            p = next_proof_profile(p);
            seen.push(p);
        }
        assert_eq!(
            seen,
            [
                ProofProfile::Srgb,
                ProofProfile::DisplayP3,
                ProofProfile::AdobeRgb,
                ProofProfile::Cmyk
            ]
        );
        assert_eq!(next_proof_profile(ProofProfile::Cmyk), ProofProfile::Srgb);
        assert_eq!(
            proof_for_export_space(ExportColorSpace::AdobeRgb),
            ProofProfile::AdobeRgb
        );
    }
}
