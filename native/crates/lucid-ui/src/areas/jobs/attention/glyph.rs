// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The row's kind icon (`KIND_ICON` through `icons.ts`): the kit holds the icons as SVG text and
//! egui has no SVG painter, so the five the bell uses are traced here from their 24x24 bodies.

use egui::{Color32, Pos2, Shape, Stroke, vec2};

use super::Kind;

/// The drawn size, px (`icon(name, 13)`).
const SIZE: f32 = 13.0;

/// The strokes of `kind`'s icon, centered on `c`.
pub(super) fn shapes(kind: Kind, c: Pos2, ink: Color32) -> Vec<Shape> {
    let k = SIZE / 24.0;
    let at = |x: f32, y: f32| c + vec2(x - 12.0, y - 12.0) * k;
    let pts = |p: &[(f32, f32)]| p.iter().map(|&(x, y)| at(x, y)).collect::<Vec<_>>();
    let pen = Stroke::new(1.2, ink);
    let line = |p: &[(f32, f32)]| Shape::line(pts(p), pen);
    let closed = |p: &[(f32, f32)]| Shape::closed_line(pts(p), pen);
    match kind.icon() {
        "shield" => vec![
            closed(&[
                (12.0, 3.0),
                (19.0, 5.6),
                (19.0, 10.6),
                (18.2, 14.2),
                (16.0, 17.4),
                (12.0, 20.0),
                (8.0, 17.4),
                (5.8, 14.2),
                (5.0, 10.6),
                (5.0, 5.6),
            ]),
            line(&[(9.0, 11.6), (11.1, 13.7), (15.0, 9.8)]),
        ],
        "chat" => vec![closed(&[
            (4.0, 5.5),
            (20.0, 5.5),
            (20.0, 15.5),
            (18.5, 17.0),
            (9.0, 17.0),
            (5.0, 20.2),
            (5.0, 17.0),
            (4.0, 15.5),
        ])],
        "clock" => vec![
            Shape::circle_stroke(c, 7.0 * k, pen),
            line(&[(12.0, 8.5), (12.0, 12.0), (14.5, 13.6)]),
        ],
        "check" => vec![line(&[(5.0, 12.5), (10.0, 17.0), (19.0, 7.0)])],
        _ => vec![
            line(&[(6.0, 6.0), (18.0, 18.0)]),
            line(&[(18.0, 6.0), (6.0, 18.0)]),
        ],
    }
}
