//! Composition guide picker for the Crop tool: classic grids (Off / Thirds / Golden / Diag) plus
//! Capture One-style **Golden Spiral** and **Golden Triangles** with flip / rotate orientation.
//! The overlay itself is drawn by `apply_crop_overlay` in `shaders/develop.wgsl`; the recipe
//! fields (`geometry.grid`, `geometry.grid_orientation`) are shared with the CLI and MCP.

use rune::{Cursor, El, Tx, col, row, text};
use rune_editor_core::CompositionGrid;
use rune_editor_core::geometry::{
    GRID_ORIENT_FLIP_H, GRID_ORIENT_FLIP_V, GRID_ORIENT_TRANSPOSE, rotate_grid_orientation,
};
use rune_kit::{Kit, SegmentedControl};

use crate::state::AppState;
use crate::tokens::{border, color, space, ty};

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
    s.update_geometry_slider_tx(true, tx, |r| r.geometry.grid = grid);
}

fn orient_btn(
    k: &Kit,
    key: &'static str,
    label: &'static str,
    active: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .justify_center()
        .px(space::SM)
        .py(space::SM)
        .radius(k.radius.sm)
        .fill(color::pill_fill(k, active))
        .hover(k.c.hover)
        .border(border::HAIRLINE, color::pill_border(k, active))
        .child(
            text(label)
                .font(ty::control_label_medium(k))
                .color(if active {
                    k.c.text_accent
                } else {
                    k.c.text_base
                })
                .truncate(),
        )
        .on_press_tx(on_press)
}

/// Body of the inspector's COMPOSITION GRID card.
pub fn composition_grid_body(s: &AppState, k: &Kit) -> El {
    let geo = &s.recipe.geometry;
    let classic_labels = CLASSIC.map(CompositionGrid::label);
    let golden_labels = GOLDEN.map(CompositionGrid::label);
    let classic =
        SegmentedControl::new(&classic_labels, CLASSIC.iter().position(|&g| g == geo.grid))
            .label("Composition grid overlay")
            .width(None)
            .on_pick(|s: &mut AppState, i, tx| {
                set_grid(s, tx, CLASSIC.get(i).copied().unwrap_or_default());
            })
            .build(k);
    let golden = SegmentedControl::new(&golden_labels, GOLDEN.iter().position(|&g| g == geo.grid))
        .label("Golden composition guide")
        .width(None)
        .on_pick(|s: &mut AppState, i, tx| {
            set_grid(
                s,
                tx,
                GOLDEN
                    .get(i)
                    .copied()
                    .unwrap_or(CompositionGrid::GoldenSpiral),
            );
        })
        .build(k);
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
