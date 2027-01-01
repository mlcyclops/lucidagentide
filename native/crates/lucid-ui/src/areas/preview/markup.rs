// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The markup layer over a preview (`wirePreviewCanvas`, `openMarkupMenu`): pen, rectangle and
//! text in five colours. One layer lies over whichever tab shows, in the page's own pixels, so it
//! stays put when the panel is resized and is wiped by the next file.

use egui::accesskit::Role;
use egui::{
    Align2, Button, Color32, CursorIcon, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextEdit, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::widgets::clipboard_menu;

/// The swatches, `#ff4d4d` first.
const COLORS: [(&str, Color32); 5] = [
    ("Red", Color32::from_rgb(0xff, 0x4d, 0x4d)),
    ("Yellow", Color32::from_rgb(0xff, 0xd2, 0x3f)),
    ("Green", Color32::from_rgb(0x46, 0xd2, 0x7e)),
    ("Blue", Color32::from_rgb(0x5e, 0x8d, 0xf2)),
    ("White", Color32::WHITE),
];
/// Line widths and the text size, in page pixels.
const PEN_WIDTH: f32 = 3.0;
const RECT_WIDTH: f32 = 2.6;
const TEXT_SIZE: f32 = 18.0;
/// The narrowest the text box is (`.prev-textin{min-width:120px}`).
const TEXT_BOX: f32 = 160.0;

/// The armed tool.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    /// The pointer goes to the page.
    #[default]
    Off,
    Pen,
    Rectangle,
    Text,
}

#[derive(Debug)]
enum Mark {
    Pen(Color32, Vec<Pos2>),
    Rectangle(Color32, Pos2, Pos2),
    Text(Color32, Pos2, String),
}

/// A text box that is being typed in.
#[derive(Debug)]
struct Typing {
    at: Pos2,
    text: String,
    /// It has yet to take the focus.
    fresh: bool,
}

/// The layer and its tool.
#[derive(Debug)]
pub(super) struct Markup {
    pub(super) tool: Tool,
    color: Color32,
    marks: Vec<Mark>,
    /// The last mark still follows the pointer.
    drawing: bool,
    typing: Option<Typing>,
}

impl Default for Markup {
    fn default() -> Self {
        Self {
            tool: Tool::Off,
            color: COLORS[0].1,
            marks: Vec::new(),
            drawing: false,
            typing: None,
        }
    }
}

impl Markup {
    /// Nothing is drawn and nothing will be: the live page can show.
    pub(super) fn is_idle(&self) -> bool {
        self.tool == Tool::Off && self.marks.is_empty() && self.typing.is_none()
    }

    /// Erases the layer.
    pub(super) fn clear(&mut self) {
        self.marks.clear();
        self.drawing = false;
        self.typing = None;
    }

    /// The menu's rows. True when the menu is done with.
    pub(super) fn menu(&mut self, ui: &mut Ui) -> bool {
        let mut done = false;
        let row = vec2(ui.available_width(), 28.0);
        for (tool, label) in [
            (Tool::Pen, "Pen"),
            (Tool::Rectangle, "Rectangle"),
            (Tool::Text, "Text"),
        ] {
            let button = Button::new(label).selected(self.tool == tool);
            if ui.add_sized(row, button).clicked() {
                self.tool = tool;
                done = true;
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            for (name, color) in COLORS {
                if swatch(ui, name, color, self.color) {
                    self.color = color;
                    // Picking a colour means drawing with it.
                    if self.tool == Tool::Off {
                        self.tool = Tool::Pen;
                    }
                }
            }
        });
        ui.separator();
        if ui.add_sized(row, Button::new("Cursor")).clicked() {
            self.tool = Tool::Off;
            done = true;
        }
        if ui.add_sized(row, Button::new("Clear markup")).clicked() {
            self.clear();
        }
        done
    }

    /// Draws the layer over `surface`, `scale` screen points to a page pixel, and takes the
    /// pointer while a tool is armed.
    pub(super) fn show(&mut self, ui: &mut Ui, surface: Rect, scale: f32) {
        let to_page = |p: Pos2| ((p - surface.min) / scale).to_pos2();
        if self.tool == Tool::Off {
            self.drawing = false;
        } else {
            self.draw(ui, surface, &to_page);
        }
        self.paint(ui, surface, scale);
        self.text_box(ui, surface, scale);
    }

    fn draw(&mut self, ui: &mut Ui, surface: Rect, to_page: &impl Fn(Pos2) -> Pos2) {
        let id = ui.scope_id().with("lucid-preview-markup");
        let response = ui.interact(surface, id, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "Markup layer"));
        let response = response.on_hover_cursor(if self.tool == Tool::Text {
            CursorIcon::Text
        } else {
            CursorIcon::Crosshair
        });
        if self.tool == Tool::Text {
            if let Some(at) = response
                .clicked()
                .then(|| response.interact_pointer_pos())
                .flatten()
            {
                self.commit_text();
                self.typing = Some(Typing {
                    at: to_page(at),
                    text: String::new(),
                    fresh: true,
                });
            }
            return;
        }
        let pointer = response.interact_pointer_pos();
        if response.drag_started()
            && let Some(start) = ui.input(|i| i.pointer.press_origin()).map(to_page)
        {
            self.marks.push(if self.tool == Tool::Pen {
                Mark::Pen(self.color, vec![start])
            } else {
                Mark::Rectangle(self.color, start, start)
            });
            self.drawing = true;
        }
        // Leaving the page ends the stroke, as `mouseleave` does.
        let inside = pointer.filter(|p| response.dragged() && surface.contains(*p));
        let Some(to) = inside.map(to_page) else {
            self.drawing = false;
            return;
        };
        if self.drawing {
            match self.marks.last_mut() {
                Some(Mark::Pen(_, points)) if points.last() != Some(&to) => points.push(to),
                Some(Mark::Rectangle(_, _, end)) => *end = to,
                _ => {}
            }
        }
    }

    fn paint(&self, ui: &Ui, surface: Rect, scale: f32) {
        let painter = ui
            .painter()
            .with_clip_rect(surface.intersect(ui.clip_rect()));
        let on_screen = |p: Pos2| surface.min + p.to_vec2() * scale;
        for mark in &self.marks {
            match mark {
                Mark::Pen(color, points) => {
                    let stroke = Stroke::new(PEN_WIDTH * scale, *color);
                    painter.line(points.iter().map(|&p| on_screen(p)).collect(), stroke);
                }
                Mark::Rectangle(color, from, to) => {
                    painter.rect_stroke(
                        Rect::from_two_pos(on_screen(*from), on_screen(*to)),
                        0.0,
                        Stroke::new(RECT_WIDTH * scale, *color),
                        StrokeKind::Middle,
                    );
                }
                Mark::Text(color, at, text) => {
                    let font = FontId::proportional(TEXT_SIZE * scale);
                    painter.text(on_screen(*at), Align2::LEFT_TOP, text, font, *color);
                }
            }
        }
    }

    fn commit_text(&mut self) {
        let Some(typing) = self.typing.take() else {
            return;
        };
        let text = typing.text.trim();
        if !text.is_empty() {
            self.marks
                .push(Mark::Text(self.color, typing.at, text.to_owned()));
        }
    }

    /// The floating input of the text tool: Enter or a press elsewhere places it, Escape drops it.
    fn text_box(&mut self, ui: &mut Ui, surface: Rect, scale: f32) {
        let color = self.color;
        let Some(typing) = &mut self.typing else {
            return;
        };
        let at = surface.min + typing.at.to_vec2() * scale;
        // Kept inside the page when the click was near its right edge.
        let left = at.x.min(surface.right() - TEXT_BOX).max(surface.left());
        let place = Rect::from_min_size(pos2(left, at.y), vec2(TEXT_BOX, 24.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(place));
        let mut field = child.add(
            TextEdit::singleline(&mut typing.text)
                .desired_width(TEXT_BOX)
                .text_color(color)
                .hint_text("type, Enter to place"),
        );
        clipboard_menu(&mut field, &mut typing.text);
        ui.ctx()
            .accesskit_node_builder(field.id, |node| node.set_label("Markup text"));
        if std::mem::take(&mut typing.fresh) {
            field.request_focus();
        } else if field.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.typing = None;
            } else {
                self.commit_text();
            }
        }
    }
}

/// One colour dot, ringed when it is the `current` one.
fn swatch(ui: &mut Ui, name: &str, color: Color32, current: Color32) -> bool {
    let picked = color == current;
    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, picked, name));
    let ring = if picked {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke.color
    };
    let radius = if picked { 11.0 } else { 10.0 };
    ui.painter()
        .circle(rect.center(), radius, color, Stroke::new(2.0, ring));
    response.clicked()
}
