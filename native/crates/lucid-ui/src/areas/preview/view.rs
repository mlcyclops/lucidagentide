// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The panel's drawing: header, path row, zoom group and the document.

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Id, Image, Label, Layout, Margin, Rect, RichText,
    ScrollArea, Stroke, StrokeKind, TextEdit, TextureHandle, Ui, UiBuilder, Visuals, pos2,
    scroll_area::{DragScroll, ScrollSource},
    vec2,
};
use lucid_ui_kit::markdown;
use lucid_ui_kit::paint::{alpha, mix};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::{CAPTION, LABEL};
use lucid_ui_kit::widgets::{clipboard_menu, keep_clear, tip_text::tip_esc, tooltip};

use super::pan::{self, Pan};
use super::tabs::{self, Strip, StripPress};
use super::tool::{Glyph, Tool};
use crate::preview_zoom::{PREVIEW_ZOOM_MAX, PREVIEW_ZOOM_MIN, ZoomMode};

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

/// A press in the zoom group.
#[derive(Clone, Copy, Debug)]
pub(super) enum Zoom {
    Fit,
    Out,
    Reset,
    In,
}

/// What the tab row shows.
pub(super) struct Row<'a> {
    pub(super) strip: Strip<'a>,
    /// The shown file, for the field's tooltip.
    pub(super) path: &'a str,
    /// Offers "Show in folder".
    pub(super) reveal: bool,
    /// The Ask Lucid tab's image shows.
    pub(super) ask_image: bool,
    pub(super) mode: ZoomMode,
    pub(super) zoom: f64,
    pub(super) pan: Pan,
}

/// What the user did on the tab row.
#[derive(Clone, Copy, Debug)]
pub(super) enum RowPress {
    Tab(StripPress),
    Open,
    Reveal,
    CopyPath,
    Zoom(Zoom),
}

/// The row's height: a tab's text with `padding: 7px 14px`, and the line below.
const ROW_H: f32 = 35.0;
/// At this width and below the row has no "+" and "-"; the "..." menu has them.
pub(super) const TIGHT: f32 = 560.0;
/// The room the header's bare buttons need, all of them, and what one of them takes of it.
pub(super) const ALL_TOOLS: f32 = 312.0;
pub(super) const TOOL_STEP: f32 = 38.0;

/// The tab row (`.preview-tabrow`): tabs, the path field with its buttons, the zoom group and Pan.
/// Returns the press, the zoom group's rect (the wheel zooms there without Ctrl) and pan mode.
pub(super) fn row(
    ui: &mut Ui,
    row: &Row<'_>,
    field: &mut String,
    field_id: Id,
    palette: &Palette,
) -> (Option<RowPress>, Rect, Pan) {
    let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
    let all = ui.available_rect_before_wrap();
    let all = all.with_max_y(all.top() + ROW_H);
    ui.painter().hline(
        all.x_range(),
        all.bottom() - 0.5,
        Stroke::new(1.0, color("line-soft")),
    );
    // `@container (max-width: 640px)` and `(max-width: 560px)`.
    let (bare, tight) = (all.width() <= 640.0, all.width() <= TIGHT);
    let (side, gap, pad) = match (bare, tight) {
        // `gap: 5px`, widened to the least room two buttons keep here.
        (_, true) => (6.0, 6.0, 8.0),
        (true, false) => (10.0, 8.0, 10.0),
        _ => (10.0, 8.0, 14.0),
    };
    let mut press = None;
    let mut group = Rect::NOTHING;
    let mut pan = row.pan;
    let inner = all.shrink2(vec2(side, 0.0));
    let place = UiBuilder::new()
        .max_rect(inner)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(place, |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let widest = inner.width() * 0.55;
        press = tabs::show(ui, &row.strip, widest, pad, row.reveal).map(RowPress::Tab);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            pan = pan_button(ui, row, bare);
            (press, group) = zoom_group(ui, row, tight, press);
            ui.spacing_mut().item_spacing.x = 6.0;
            let icon = |glyph, label, tip, bare| Tool {
                bare,
                ..Tool::new(Glyph::Icon(glyph), label, tip)
            };
            if row.ask_image {
                let tip = "Copy path|Copy the edited image's full path.";
                if icon("copy", "Copy path", tip, true).show(ui).clicked() {
                    press = Some(RowPress::CopyPath);
                }
            }
            if row.reveal {
                let tip = "Show in folder|Open the containing folder in your file manager with this \
                           file selected.";
                if icon("folder", "Show in folder", tip, true).show(ui).clicked() {
                    press = Some(RowPress::Reveal);
                }
            }
            let tip = "Open|Load the path in the field into this preview tab.";
            if icon("download", "Open", tip, false).show(ui).clicked() {
                press = Some(RowPress::Open);
            }
            if path_field(ui, row.path, field, field_id, palette) {
                press = Some(RowPress::Open);
            }
        });
    });
    ui.advance_cursor_after_rect(all);
    (press, group, pan)
}

/// `#prevPan`. Returns pan mode after it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn pan_button(ui: &mut Ui, row: &Row<'_>, bare: bool) -> Pan {
    let on = row.pan == Pan::On;
    let button = Tool {
        bare,
        on,
        ..Tool::new(
            Glyph::Icon("move"),
            if on { "Panning \u{b7} Esc" } else { "Pan" },
            "Grab and drag the preview to pan a zoomed or oversized page. Escape returns to page \
             interaction; arrow keys also pan.",
        )
    };
    let button = ui
        .add_enabled_ui(!row.path.is_empty(), |ui| button.show(ui))
        .inner;
    let mut pan = row.pan;
    if pan == Pan::Left {
        button.request_focus();
        pan = Pan::Off;
    }
    if button.clicked() {
        pan = if on { Pan::Off } else { Pan::On };
    }
    pan
}

/// `.preview-zoom`, right to left. Returns the press (`before` when there is none) and its rect.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn zoom_group(
    ui: &mut Ui,
    row: &Row<'_>,
    tight: bool,
    before: Option<RowPress>,
) -> (Option<RowPress>, Rect) {
    let mut press = before;
    let percent = format!("{:.0}%", row.zoom * 100.0);
    let group = ui.scope(|ui| {
        // `gap: 2px`, widened to the least room two buttons keep here.
        ui.spacing_mut().item_spacing.x = 6.0;
        let mut step = |ui: &mut Ui, zoom, enabled, tool: Tool<'_>| {
            let shown = ui.add_enabled_ui(enabled, |ui| tool.show(ui)).inner;
            if shown.clicked() {
                press = Some(RowPress::Zoom(zoom));
            }
        };
        let small = |label, tip| Tool {
            min_width: 26.0,
            ..Tool::text(label, tip)
        };
        if !tight {
            let room = row.zoom < PREVIEW_ZOOM_MAX;
            step(ui, Zoom::In, room, small("+", "Zoom in"));
        }
        let reset = Tool {
            min_width: 46.0,
            ..Tool::text(&percent, "Reset to 100%")
        };
        step(ui, Zoom::Reset, true, reset);
        if !tight {
            let room = row.zoom > PREVIEW_ZOOM_MIN;
            step(ui, Zoom::Out, room, small("-", "Zoom out"));
        }
        let fit = Tool {
            on: row.mode == ZoomMode::Fit,
            ..small(
                "Fit",
                "Fit|Show the whole page in the panel (on by default). Picking a zoom turns it off; \
                 Fit turns it back on.",
            )
        };
        step(ui, Zoom::Fit, true, fit);
    });
    (press, group.response.rect)
}

/// `.prev-pathin`. True when Enter was pressed in it.
fn path_field(ui: &mut Ui, path: &str, field: &mut String, id: Id, palette: &Palette) -> bool {
    let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
    let style = LABEL.mono();
    // `min-width: 0`: it gives way to the tabs and tools instead of lying over them.
    let width = ui.available_width().max(0.0);
    let format = style.format(ui.ctx(), color("txt"));
    let (font, hint) = (
        format.font_id,
        RichText::new("Open a local file\u{2026} (path or file://)").color(color("txt-4")),
    );
    let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), egui::Sense::hover());
    keep_clear(ui.ctx(), rect);
    let back = ui.painter().add(egui::Shape::Noop);
    let text = TextEdit::singleline(field)
        .id(id)
        .frame(Frame::NONE)
        .margin(Margin::symmetric(9, 0))
        .align(egui::Align2::LEFT_CENTER)
        .font(font.clone())
        .text_color(color("txt"))
        .hint_text(hint.font(font))
        .desired_width(width);
    let mut shown = ui.put(rect, text);
    clipboard_menu(&mut shown, field);
    ui.ctx()
        .accesskit_node_builder(shown.id, |node| node.set_label(PATH_NAME));
    let line = if shown.has_focus() {
        "accent"
    } else if shown.hovered() {
        "line-strong"
    } else {
        "line"
    };
    let mut shapes = Vec::new();
    if shown.has_focus() {
        let glow = color("accent-dim");
        shapes.push(egui::Shape::rect_filled(rect.expand(2.0), 9.0, glow));
    }
    shapes.push(egui::Shape::rect_filled(rect, 7.0, color("bg-0")));
    let line = Stroke::new(1.0, color(line));
    shapes.push(egui::Shape::rect_stroke(
        rect,
        7.0,
        line,
        StrokeKind::Inside,
    ));
    ui.painter().set(back, egui::Shape::Vec(shapes));
    let entered = shown.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    // The whole path, but only where the field cuts it.
    let cut = !path.is_empty() && !shown.has_focus() && {
        let whole = style.one_line(ui.ctx(), path, Color32::WHITE, f32::INFINITY);
        whole.size().x > width - 18.0
    };
    if cut {
        tooltip(shown, &tip_esc(path));
    }
    entered
}

/// The shown file's name after the panel's title (`#prevKind`).
pub(super) fn name(ui: &mut Ui, name: &str, palette: &Palette) {
    if name.is_empty() || ui.available_width() < 24.0 {
        return;
    }
    let ink = palette.color("txt-3").unwrap_or(Color32::GRAY);
    let rect = ui.available_rect_before_wrap();
    let text = CAPTION
        .weight(600.0)
        .upper()
        .one_line(ui.ctx(), name, ink, rect.width());
    let at = pos2(rect.left(), rect.center().y - text.size().y / 2.0);
    let place = Rect::from_min_size(at, text.size());
    let shown = ui.interact(place, ui.scope_id().with("name"), egui::Sense::hover());
    shown.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, name));
    ui.painter().galley(at, text, ink);
}

/// Decodes and uploads a photograph of a page.
pub(super) fn upload(ui: &Ui, png: &[u8]) -> Result<Picture, String> {
    let max = ui.input(|i| i.max_texture_side);
    let picture = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|_| "the picture is damaged".to_owned())?;
    let rgba = picture.into_rgba8();
    let dims = [rgba.width(), rgba.height()].map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    if dims.iter().any(|n| *n == 0 || *n > max) {
        return Err("the picture has no usable size".to_owned());
    }
    let pixels = egui::ColorImage::from_rgba_unmultiplied(dims, rgba.as_raw());
    let options = super::doc::PICTURE_SAMPLING;
    Ok(Picture(ui.ctx().load_texture(
        "lucid-preview-still",
        pixels,
        options,
    )))
}

/// What egui drew, as PNG.
pub(super) fn encode(image: &egui::ColorImage) -> Result<Vec<u8>, String> {
    let [w, h] = image.resolution().map(|n| u32::try_from(n).unwrap_or(0));
    if w == 0 || h == 0 {
        return Err("the picture is empty".to_owned());
    }
    let rgb: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|p| [p.r(), p.g(), p.b()])
        .collect();
    let mut out = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut out,
        &rgb,
        w,
        h,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// The photograph of a live page, where the page was.
pub(super) fn still(ui: &mut Ui, picture: &Picture, room: Rect) {
    let size = picture.0.resolution_vec2() / ui.ctx().pixels_per_point();
    let at = Rect::from_min_size(room.min, size);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter()
        .with_clip_rect(room)
        .image(picture.0.id(), at, uv, Color32::WHITE);
    ui.advance_cursor_after_rect(room);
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
    // A document is a dark page whatever the app theme. A picture is white only under itself, for
    // one with see-through parts; around it the panel shows.
    let paper = match page {
        Page::Markdown(_) | Page::Text(_) => Some(PAGE),
        Page::Image(_) | Page::Note(_) => None,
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
        // Whole points: a fraction over the panel's width would bring a scroll bar.
        let base = natural * (device.unwrap_or(width.floor()) / natural.x.max(1.0)).min(1.0);
        ui.add(
            Image::from_texture(texture)
                .fit_to_exact_size(base * zoom)
                .bg_fill(Color32::WHITE),
        )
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
