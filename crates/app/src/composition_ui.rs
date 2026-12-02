//! Composition guide picker for the Crop tool: classic grids (Off / Thirds / Golden / Diag) plus
//! Capture One-style **Golden Spiral** and **Golden Triangles** with flip / rotate orientation.
//! The overlay itself is drawn by `apply_crop_overlay` in `shaders/develop.wgsl`; the recipe
//! fields (`geometry.grid`, `geometry.grid_orientation`) are shared with the CLI and MCP.

use darkrune_core::CompositionGrid;
use darkrune_core::geometry::{
    GRID_ORIENT_FLIP_H, GRID_ORIENT_FLIP_V, GRID_ORIENT_TRANSPOSE, rotate_grid_orientation,
};
use rune::{El, Tx, col, row, text};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, size, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_PILL};
use crate::ui::{StudioSegment, StudioSegmented};
use crate::widgets::apply_calm_pill_border;

const CLASSIC: [CompositionGrid; 4] = [
    CompositionGrid::None,
    CompositionGrid::RuleOfThirds,
    CompositionGrid::GoldenRatio,
    CompositionGrid::Diagonal,
];
const GOLDEN: [CompositionGrid; 2] = [
    CompositionGrid::GoldenSpiral,
    CompositionGrid::GoldenTriangles,
];

fn set_grid(s: &mut AppState, tx: &mut Tx, grid: CompositionGrid) {
    s.camera.grid_overlay_always = grid != CompositionGrid::None;
    s.update_geometry_slider_tx(true, tx, |r| r.geometry.grid = grid);
}

fn orient_btn(
    k: &Kit,
    key: &'static str,
    label: &'static str,
    active: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let theme = tokens::active_theme();
    apply_calm_pill_border(
        row()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .press_scale(0.97)
            .grow(1.0)
            .min_w(0.0)
            .h(size::PILL_H)
            .center()
            .px(space::SM)
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(if active {
                theme.accent_soft
            } else {
                theme.recessed_bg
            })
            .hover(if active {
                theme.accent_soft
            } else {
                theme.recessed_hover
            })
            .mark(if active { MARK_PILL } else { MARK_CONTROL })
            .child(
                text(label)
                    .font(if active {
                        ty::button_compact(k)
                    } else {
                        ty::button_compact_rest(k)
                    })
                    .color(if active { theme.accent } else { theme.ink })
                    .truncate_fade(),
            )
            .on_press_tx(on_press),
        theme,
        active,
    )
}

/// Body of the inspector's COMPOSITION GRID card.
pub fn composition_grid_body(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let geo = &s.recipe.geometry;
    let classic = StudioSegmented::new(
        "comp-grid-classic",
        geo.grid,
        CLASSIC
            .iter()
            .map(|&g| StudioSegment::new(g, g.label()))
            .collect(),
    )
    .compact(true)
    .full_width(true)
    .aria_label("Composition grid overlay")
    .on_select(|s: &mut AppState, g, tx| set_grid(s, tx, g))
    .build(theme);
    let golden = StudioSegmented::new(
        "comp-grid-golden",
        geo.grid,
        GOLDEN
            .iter()
            .map(|&g| StudioSegment::new(g, g.label()))
            .collect(),
    )
    .compact(true)
    .full_width(true)
    .aria_label("Golden composition guide")
    .on_select(|s: &mut AppState, g, tx| set_grid(s, tx, g))
    .build(theme);
    let mut body = col()
        .key("composition-grid-body")
        .w_full()
        .gap(space::ROW_GAP)
        .child(classic)
        .child(golden);
    if geo.grid.is_oriented() {
        let o = geo.grid_orientation;
        let spiral = geo.grid == CompositionGrid::GoldenSpiral;
        let mut orient = row().w_full().gap(space::PILL_GAP).child(orient_btn(
            k,
            "btn-guide-flip-h",
            "Flip H",
            o & GRID_ORIENT_FLIP_H != 0,
            |s, tx| {
                s.update_geometry_slider_tx(true, tx, |r| {
                    r.geometry.grid_orientation ^= GRID_ORIENT_FLIP_H;
                });
            },
        ));
        if spiral {
            orient = orient
                .child(orient_btn(
                    k,
                    "btn-guide-flip-v",
                    "Flip V",
                    o & GRID_ORIENT_FLIP_V != 0,
                    |s, tx| {
                        s.update_geometry_slider_tx(true, tx, |r| {
                            r.geometry.grid_orientation ^= GRID_ORIENT_FLIP_V;
                        });
                    },
                ))
                .child(orient_btn(
                    k,
                    "btn-guide-rotate",
                    "↻ Rotate",
                    o & GRID_ORIENT_TRANSPOSE != 0,
                    |s, tx| {
                        s.update_geometry_slider_tx(true, tx, |r| {
                            r.geometry.grid_orientation =
                                rotate_grid_orientation(r.geometry.grid_orientation);
                        });
                    },
                ));
        }
        body = body.child(orient);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_covers_every_grid_mode_once() {
        let mut all: Vec<_> = CLASSIC.iter().chain(GOLDEN.iter()).copied().collect();
        all.dedup();
        assert_eq!(all.as_slice(), CompositionGrid::ALL.as_slice());
    }
}
