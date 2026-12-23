// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The panel's drawing: header, path row, zoom group and the document.

use egui::{
    Align, Button, Color32, CornerRadius, FontId, Frame, Id, Image, Label, Layout, Margin, Rect,
    RichText, ScrollArea, Stroke, TextEdit, TextureHandle, Ui, Visuals,
    scroll_area::{DragScroll, ScrollSource},
    vec2,
};
use lucid_ui_kit::markdown;
use lucid_ui_kit::paint::{alpha, mix};
use lucid_ui_kit::theme::Palette;

use super::pan::{self, Pan};
use crate::preview_zoom::ZoomMode;

/// The reading column of a markdown file (`.md{max-width:820px}`).
const COLUMN: f32 = 820.0;
/// The served document's page and text colours (`MD_CSS`, `PRE_CSS`), the same in every theme.
const PAGE: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x10);
const PAGE_TEXT: Color32 = Color32::from_rgb(0xd8, 0xdb, 0xe4);
const PAGE_HEADING: Color32 = Color32::from_rgb(0xf0, 0xf2, 0xf8);
const PAGE_LINK: Color32 = Color32::from_rgb(0x8a, 0xb4, 0xff);
const PAGE_CODE: Color32 = Color32::from_rgb(0x12, 0x12, 0x1a);
/// The path field's accessible name (`aria-label`).
const PATH_NAME: &str = "Open a local file";
/// The message shown before anything is opened.
pub(super) const EMPTY: &str =
    "Open a local file to preview it here - paste its path above and press Open.";

/// An uploaded picture.
pub(super) struct Picture(pub(super) TextureHandle);

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Picture").field(&self.0.id()).finish()
    }
}

/// What the body shows.
#[derive(Debug)]
pub(super) enum Page<'a> {
    Note(&'a str),
    Markdown(&'a markdown::Doc),
    Text(&'a [String]),
    Image(&'a Picture),
}

/// The path field and Open. True when the user asked to open what the field holds.
pub(super) fn path_row(ui: &mut Ui, id: Id, path: &mut String) -> bool {
    ui.horizontal(|ui| {
        // Right to left, so Open keeps its size and the field takes the rest of the row.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let open = ui.button("Open").clicked();
            let field = ui.add(
                TextEdit::singleline(path)
                    .id(id)
                    .desired_width(ui.available_width())
                    .hint_text("Open a local file\u{2026} (path or file://)"),
            );
            ui.ctx()
                .accesskit_node_builder(field.id, |node| node.set_label(PATH_NAME));
            open || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        })
        .inner
    })
    .inner
}

/// A press in the zoom group.
#[derive(Clone, Copy, Debug)]
pub(super) enum Zoom {
    Fit,
    Out,
    Reset,
    In,
}

/// The header: the title, the file's name, the zoom group and, at the right edge, what `tools` adds
/// (right to left). Returns the press and the group's rect (the wheel zooms there without Ctrl).
pub(super) fn header(
    ui: &mut Ui,
    name: &str,
    mode: ZoomMode,
    zoom: f64,
    tools: impl FnOnce(&mut Ui),
) -> (Option<Zoom>, Rect) {
    let mut press = None;
    let mut over = Rect::NOTHING;
    ui.horizontal(|ui| {
        // The title is in the panel's head, drawn by the shell.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            tools(ui);
            let group = ui.scope(|ui| {
                if ui.button("+").clicked() {
                    press = Some(Zoom::In);
                }
                let percent = format!("{:.0}%", zoom * 100.0);
                if ui
                    .add(Button::new(percent).min_size(vec2(56.0, 0.0)))
                    .on_hover_text("Reset to 100%")
                    .clicked()
                {
                    press = Some(Zoom::Reset);
                }
                if ui.button("-").clicked() {
                    press = Some(Zoom::Out);
                }
                if ui
                    .add(Button::new("Fit").selected(mode == ZoomMode::Fit))
                    .on_hover_text("Show the whole page in the panel")
                    .clicked()
                {
                    press = Some(Zoom::Fit);
                }
            });
            over = group.response.rect;
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(name).weak()).truncate());
            });
        });
    });
    (press, over)
}

/// The live "reviewing / testing" pill (`.preview-pill`), centered in its own row.
pub(super) fn pill(ui: &mut Ui, palette: &Palette, label: &str) {
    let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
    let (accent, ground, ink) = (color("accent"), color("bg-1"), color("txt"));
    ui.vertical_centered(|ui| {
        Frame::new()
            .inner_margin(Margin::symmetric(12, 5))
            .corner_radius(CornerRadius::same(255))
            .fill(mix(accent, 0.22, ground))
            .stroke(Stroke::new(1.0, alpha(accent, 0.55)))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(320.0));
                ui.add(Label::new(RichText::new(label).size(12.0).strong().color(ink)).truncate());
            });
    });
}

/// How the page is shown.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct At {
    /// The width a device viewport lays the page out at, in its own pixels.
    pub(super) device: Option<f32>,
    /// Pan mode: a drag moves the page.
    pub(super) pan: Pan,
}

/// Draws the document at `zoom`. `load` numbers the opened files, so each starts at the top.
pub(super) fn body(ui: &mut Ui, page: &Page<'_>, zoom: f32, load: u64, at: At) {
    // A document is a dark page and a picture a white one, whatever the app theme.
    let paper = match page {
        Page::Markdown(_) | Page::Text(_) => Some(PAGE),
        Page::Image(_) => Some(Color32::WHITE),
        Page::Note(_) => None,
    };
    if let Some(paper) = paper {
        ui.painter()
            .rect_filled(ui.available_rect_before_wrap(), 0.0, paper);
    }
    // Pan mode's surface does the dragging; under a device frame the outer view pans, so the page
    // itself keeps still.
    let source = match (at.pan == Pan::On, at.device) {
        (false, _) => ScrollSource::default(),
        (true, None) => ScrollSource {
            drag: DragScroll::Never,
            ..ScrollSource::default()
        },
        (true, Some(_)) => ScrollSource::NONE,
    };
    ScrollArea::both()
        .id_salt(("lucid-preview", load))
        .auto_shrink(false)
        .scroll_source(source)
        .show_viewport(ui, |ui, viewport| {
            document(ui, page, paper, zoom, load, at.device);
            if at.pan == Pan::On && at.device.is_none() {
                pan::surface(ui, viewport);
            }
        });
}

/// The page inside the scrolled view.
fn document(
    ui: &mut Ui,
    page: &Page<'_>,
    paper: Option<Color32>,
    zoom: f32,
    load: u64,
    device: Option<f32>,
) {
    let width = ui.available_width();
    if let Page::Image(Picture(texture)) = page {
        // `img{max-width:100%}`, then the zoom.
        let natural = texture.resolution_vec2();
        let base = natural * (device.unwrap_or(width) / natural.x.max(1.0)).min(1.0);
        ui.add(Image::from_texture(texture).fit_to_exact_size(base * zoom))
            .on_hover_text(format!("{} \u{d7} {}", natural.x, natural.y));
        return;
    }
    let style = ui.style_mut();
    if paper.is_some() {
        let mut page = Visuals::dark();
        page.widgets.noninteractive.fg_stroke.color = PAGE_TEXT;
        page.widgets.active.fg_stroke.color = PAGE_HEADING;
        page.hyperlink_color = PAGE_LINK;
        page.code.bg_color = PAGE_CODE;
        page.extreme_bg_color = PAGE_CODE;
        style.visuals = page;
    }
    for font in style.text_styles.values_mut() {
        *font = FontId::new(font.size * zoom, font.family.clone());
    }
    style.spacing.item_spacing *= zoom;
    // `.md{padding:28px 24px}` and `pre{padding:16px 20px}`, scaled with a device's page.
    let scale = if device.is_some() { zoom } else { 1.0 };
    let padded = |x, y| Frame::new().inner_margin(Margin::from(vec2(x, y) * scale));
    match page {
        Page::Markdown(doc) => {
            padded(24.0, 28.0).show(ui, |ui| {
                let width = ui.available_width();
                let column = (COLUMN * zoom).min(width);
                ui.horizontal_top(|ui| {
                    ui.add_space(((width - column) / 2.0).max(0.0));
                    ui.vertical(|ui| {
                        ui.set_max_width(column);
                        markdown::show(ui, doc);
                    });
                });
            });
        }
        Page::Text(pieces) => {
            padded(20.0, 16.0).show(ui, |ui| source(ui, pieces, load));
        }
        Page::Note(note) => {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(*note).weak());
            });
        }
        Page::Image(_) => {}
    }
}

/// Wrapped monospace source. A piece that was measured at this width and zoom and is off screen only
/// keeps its place.
fn source(ui: &mut Ui, pieces: &[String], load: u64) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = ui.available_width();
    let size = egui::TextStyle::Monospace.resolve(ui.style()).size;
    for (i, piece) in pieces.iter().enumerate() {
        let id = ui
            .scope_id()
            .with((load, i, width.to_bits(), size.to_bits()));
        if let Some(height) = ui.data(|d| d.get_temp::<f32>(id)) {
            let place = egui::Rect::from_min_size(ui.cursor().min, vec2(width, height));
            if !ui.is_rect_visible(place) {
                ui.allocate_space(place.size());
                continue;
            }
        }
        let drawn = ui.add(Label::new(RichText::new(piece).monospace()).wrap());
        ui.data_mut(|d| d.insert_temp(id, drawn.rect.height()));
    }
}
