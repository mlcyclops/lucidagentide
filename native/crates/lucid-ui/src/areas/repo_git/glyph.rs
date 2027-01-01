// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The few glyphs of the renderer's `icons.ts` this area paints (the kit keeps them as SVG text
//! and egui draws no SVG), and one-line text for hand-painted widgets.

use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, FontId, Galley, Painter, Pos2, Rect, Shape, Stroke, TextFormat, Ui, pos2};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub(super) enum Glyph {
    Git,
    Folder,
    Sliders,
    ArrowRight,
}

/// Paints `glyph` into the square `rect`, in the SVG's 24 unit coordinates.
pub(super) fn paint(painter: &Painter, rect: Rect, glyph: Glyph, color: Color32) {
    let unit = rect.width() / 24.0;
    let at = |x: f32, y: f32| pos2(rect.left() + x * unit, rect.top() + y * unit);
    let stroke = Stroke::new(1.6 * unit.max(0.6), color);
    let line = |points: &[(f32, f32)]| {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| at(x, y)).collect();
        painter.add(Shape::line(points, stroke));
    };
    match glyph {
        Glyph::Git => {
            for (x, y) in [(7.0, 6.8), (7.0, 17.2), (17.0, 7.9)] {
                painter.circle_stroke(at(x, y), 1.7 * unit, stroke);
            }
            line(&[(7.0, 8.5), (7.0, 15.5)]);
            line(&[
                (17.0, 9.6),
                (17.0, 10.5),
                (15.8, 13.3),
                (13.0, 14.5),
                (7.0, 14.5),
            ]);
        }
        Glyph::Folder => line(&[
            (4.0, 7.5),
            (5.5, 6.0),
            (8.8, 6.0),
            (10.5, 8.0),
            (18.5, 8.0),
            (20.0, 9.5),
            (20.0, 16.5),
            (18.5, 18.0),
            (5.5, 18.0),
            (4.0, 16.5),
            (4.0, 7.5),
        ]),
        Glyph::Sliders => {
            for points in [
                [(5.0, 8.0), (12.0, 8.0)],
                [(16.0, 8.0), (19.0, 8.0)],
                [(5.0, 16.0), (8.0, 16.0)],
                [(12.0, 16.0), (19.0, 16.0)],
                [(14.0, 6.0), (14.0, 10.0)],
                [(8.0, 14.0), (8.0, 18.0)],
            ] {
                line(&points);
            }
        }
        Glyph::ArrowRight => {
            line(&[(5.0, 12.0), (18.0, 12.0)]);
            line(&[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)]);
        }
    }
}

/// `text` laid out on one line at most `max_width` wide, cut with an ellipsis.
pub(super) fn one_line(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping::truncate_at_width(max_width.max(0.0));
    ui.painter().layout_job(job)
}
