// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The markup layer over a preview, checked on the shapes it paints.

mod preview_fake;

use egui::accesskit::Role;
use egui::epaint::{ClippedShape, Shape};
use egui::{Color32, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use preview_fake::{NARROW, State, agent, click, harness, harness_at, has, open};

const RED: Color32 = Color32::from_rgb(0xff, 0x4d, 0x4d);
const GREEN: Color32 = Color32::from_rgb(0x46, 0xd2, 0x7e);

fn walk<'a>(shape: &'a Shape, out: &mut Vec<&'a Shape>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
        other => out.push(other),
    }
}

fn shapes<'h>(h: &'h Harness<'static, State>) -> Vec<&'h Shape> {
    let mut out = Vec::new();
    for ClippedShape { shape, .. } in &h.output().shapes {
        walk(shape, &mut out);
    }
    out
}

/// The outlined rectangles drawn in `color` at the markup's width, as screen rects. The swatches
/// are circles, so nothing else matches.
fn boxes(h: &Harness<'static, State>, color: Color32) -> Vec<Rect> {
    shapes(h)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.stroke.color == color && r.stroke.width > 2.0 => Some(r.rect),
            _ => None,
        })
        .collect()
}

/// The strokes of the pen: their points.
fn lines(h: &Harness<'static, State>, color: Color32) -> Vec<Vec<Pos2>> {
    shapes(h)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Path(p)
                if p.stroke.color == egui::epaint::ColorMode::Solid(color)
                    && p.stroke.width > 2.0 =>
            {
                Some(p.points.clone())
            }
            _ => None,
        })
        .collect()
}

fn texts(h: &Harness<'static, State>, text: &str, color: Color32) -> usize {
    shapes(h)
        .into_iter()
        .filter(|shape| {
            matches!(shape, Shape::Text(t) if t.galley.text() == text && t.fallback_color == color)
        })
        .count()
}

/// Opens the markup tools and presses `row`.
fn tool(h: &mut Harness<'static, State>, row: &str) {
    click(h, "More preview actions");
    click(h, "Markup tools");
    click(h, row);
}

fn drag(h: &mut Harness<'static, State>, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from.lerp(to, 0.5));
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    h.drop_at(to);
    h.run_steps(3);
}

fn press(h: &mut Harness<'static, State>, at: Pos2) {
    h.hover_at(at);
    h.run_steps(2);
    h.drag_at(at);
    h.drop_at(at);
    h.run_steps(3);
}

fn corner(h: &Harness<'static, State>) -> Pos2 {
    h.get_by_role(Role::Image).rect().min
}

#[test]
fn a_rectangle_stays_on_the_page_through_a_resize_and_a_new_file_clears_it() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    tool(&mut h, "Rectangle");
    let at = corner(&h);
    drag(&mut h, at + vec2(20.0, 30.0), at + vec2(120.0, 90.0));
    let drawn = boxes(&h, RED);
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert!(
        (drawn[0].min - (at + vec2(20.0, 30.0))).length() < 1.5,
        "{drawn:?}"
    );
    assert!(
        (drawn[0].max - (at + vec2(120.0, 90.0))).length() < 1.5,
        "{drawn:?}"
    );

    h.set_size(NARROW);
    h.run_steps(5);
    let after = boxes(&h, RED);
    let moved = after[0].min - corner(&h);
    assert!((moved - vec2(20.0, 30.0)).length() < 1.5, "{moved:?}");
    assert!((after[0].size() - vec2(100.0, 60.0)).length() < 1.5);

    open(&mut h, "/tmp/mine.md");
    assert_eq!(boxes(&h, RED).len(), 0);
}

#[test]
fn pen_strokes_take_the_picked_colour_and_clear_erases_them() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    // Picking a colour arms the pen; the tools stay open.
    click(&mut h, "More preview actions");
    click(&mut h, "Markup tools");
    click(&mut h, "Green");
    assert!(has(&h, "Clear markup"));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    let at = corner(&h);
    drag(&mut h, at + vec2(10.0, 10.0), at + vec2(100.0, 60.0));
    let drawn = lines(&h, GREEN);
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert!(drawn[0].len() >= 3);
    assert!((drawn[0][0] - (at + vec2(10.0, 10.0))).length() < 1.5);

    tool(&mut h, "Clear markup");
    assert_eq!(lines(&h, GREEN).len(), 0);
}

#[test]
fn leaving_the_page_ends_the_stroke() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    tool(&mut h, "Rectangle");
    let at = corner(&h);
    let from = at + vec2(20.0, 30.0);
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(at + vec2(80.0, 80.0));
    h.run_steps(2);
    // Over the toolbar above, then back: the rectangle no longer follows.
    h.hover_at(pos2(at.x + 40.0, 5.0));
    h.run_steps(2);
    h.hover_at(at + vec2(200.0, 150.0));
    h.run_steps(2);
    h.drop_at(at + vec2(200.0, 150.0));
    h.run_steps(3);
    let drawn = boxes(&h, RED);
    assert!(
        (drawn[0].size() - vec2(60.0, 50.0)).length() < 1.5,
        "{drawn:?}"
    );
}

#[test]
fn typed_text_is_placed_by_enter_and_dropped_by_escape() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    tool(&mut h, "Text");
    let at = corner(&h);
    press(&mut h, at + vec2(30.0, 40.0));
    h.get_by_label("Markup text").type_text("  fix this  ");
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Markup text").is_none());
    assert_eq!(texts(&h, "fix this", RED), 1);

    press(&mut h, at + vec2(30.0, 90.0));
    h.get_by_label("Markup text").type_text("not this");
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Markup text").is_none());
    assert_eq!(texts(&h, "not this", RED), 0);

    // A press elsewhere places what was typed and starts the next box.
    press(&mut h, at + vec2(30.0, 120.0));
    h.get_by_label("Markup text").type_text("first");
    h.run_steps(3);
    press(&mut h, at + vec2(200.0, 120.0));
    assert_eq!(texts(&h, "first", RED), 1);
}

#[test]
fn cursor_disarms_and_pan_puts_the_tool_down() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    tool(&mut h, "Pen");
    assert!(h.query_by_label("Markup layer").is_some());
    tool(&mut h, "Cursor");
    assert!(h.query_by_label("Markup layer").is_none());

    tool(&mut h, "Pen");
    click(&mut h, "Pan");
    assert!(h.query_by_label("Markup layer").is_none());
    let at = corner(&h);
    drag(&mut h, at + vec2(10.0, 10.0), at + vec2(100.0, 60.0));
    assert_eq!(lines(&h, RED).len(), 0);

    // And arming a tool ends pan.
    tool(&mut h, "Pen");
    assert!(h.query_by_label("Pan").is_some());
    assert!(h.query_by_label("Markup layer").is_some());
}

#[test]
fn an_empty_tab_has_no_layer_and_one_layer_lies_over_every_tab() {
    let mut h = harness_at("lucid-dark", preview_fake::WIDE);
    tool(&mut h, "Pen");
    assert!(h.query_by_label("Markup layer").is_none());
    open(&mut h, "/tmp/chart.png");
    let at = corner(&h);
    drag(&mut h, at + vec2(10.0, 10.0), at + vec2(100.0, 60.0));
    agent(&mut h, "/tmp/agent.md");
    click(&mut h, "Agent");
    // A load behind your back leaves the drawing; it lies over whichever tab shows.
    assert_eq!(lines(&h, RED).len(), 1);
    click(&mut h, "More preview actions");
    assert!(
        h.get_by_label("Markup tools")
            .accesskit_node()
            .toggled()
            .is_some()
    );
}
