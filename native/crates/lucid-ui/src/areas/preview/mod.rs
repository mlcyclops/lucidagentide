// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `preview` area. Ported so far: opening a local markdown, text or image file by path, with
//! zoom. Pages, drawings and PDFs wait for the web view. See `PORTING.md`.

mod doc;
mod view;

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Event, MouseWheelUnit, Rect, Ui};
use lucid_ui_kit::markdown;

use self::doc::{Loaded, Target};
use self::view::{Page, Picture, Zoom};
use super::{Area, AreaCtx, AreaId, EngineCall};
use crate::preview_tabs::unquote;
use crate::preview_zoom::{
    PreviewWheelSteps, ZoomMode, ZoomStep, preview_layout, step_preview_zoom,
};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(PreviewArea::default())
}

/// Where the engine's answer lands. Each open makes a new one, so a late reply to an earlier
/// open is dropped with its inbox.
type Inbox = Arc<Mutex<Option<Loaded>>>;

#[derive(Debug)]
enum Shown {
    Note(String),
    Loading(Inbox),
    Markdown(markdown::Doc),
    Text(Vec<String>),
    Image(Picture),
}

/// The preview panel.
#[derive(Debug)]
pub struct PreviewArea {
    /// The path field.
    path: String,
    /// The opened local file's name.
    name: String,
    /// Its path; the field may hold another one by now.
    target: String,
    shown: Shown,
    /// Counts opens.
    load: u64,
    mode: ZoomMode,
    wheel: PreviewWheelSteps,
}

impl Default for PreviewArea {
    fn default() -> Self {
        Self {
            path: String::new(),
            name: String::new(),
            target: String::new(),
            shown: Shown::Note(view::EMPTY.to_owned()),
            load: 0,
            mode: ZoomMode::Fit,
            wheel: PreviewWheelSteps::default(),
        }
    }
}

impl PreviewArea {
    /// Loads what the path field holds, fresh from disk even for the same file.
    fn open(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let target = unquote(&self.path);
        if target.is_empty() {
            return;
        }
        self.load += 1;
        self.name.clear();
        self.shown = match doc::classify(&target) {
            Target::Blocked => Shown::Note(doc::BLOCKED.to_owned()),
            Target::Remote => Shown::Note(doc::REMOTE.to_owned()),
            Target::Local => {
                doc::label(&target).clone_into(&mut self.name);
                self.target.clone_from(&target);
                let inbox = Inbox::default();
                let reply_to = Arc::clone(&inbox);
                let max_side = ui.input(|i| i.max_texture_side);
                ctx.engine().call(
                    EngineCall::get(lucid_api::workspace::preview_file_path(&target)),
                    Box::new(move |r| {
                        let loaded = match r {
                            Ok(body) => doc::load(&body, max_side),
                            Err(e) => Loaded::Message(format!("Can't preview this file - {e}.")),
                        };
                        *reply_to.lock().unwrap_or_else(PoisonError::into_inner) = Some(loaded);
                    }),
                );
                Shown::Loading(inbox)
            }
        };
    }

    fn land(&mut self, ui: &Ui) {
        let Shown::Loading(inbox) = &self.shown else {
            return;
        };
        let Some(loaded) = inbox.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            return;
        };
        self.shown = match loaded {
            Loaded::Markdown(doc) => Shown::Markdown(doc),
            Loaded::Text(text) => Shown::Text(text),
            Loaded::Image(pixels) => Shown::Image(Picture(ui.ctx().load_texture(
                "lucid-preview",
                pixels,
                doc::PICTURE_SAMPLING,
            ))),
            Loaded::Message(note) => Shown::Note(note),
        };
    }

    /// The zoom on screen. No native document reports a size of its own, so "Fit" is what
    /// [`preview_layout`] picks without one.
    fn zoom(&self, ui: &Ui) -> f64 {
        let size = ui.available_size();
        preview_layout(f64::from(size.x), f64::from(size.y), None, self.mode).zoom
    }

    fn press(&mut self, press: Zoom, shown: f64) {
        self.mode = match press {
            Zoom::Fit => ZoomMode::Fit,
            Zoom::Reset => ZoomMode::Manual(1.0),
            Zoom::In => ZoomMode::Manual(step_preview_zoom(shown, ZoomStep::In)),
            Zoom::Out => ZoomMode::Manual(step_preview_zoom(shown, ZoomStep::Out)),
        };
    }

    /// Ctrl/Meta+wheel over the panel, or the plain wheel over the zoom group.
    fn wheel(&mut self, ui: &Ui, group: Rect, shown: f64) {
        let over_group = ui.rect_contains_pointer(group);
        let over_panel = ui.rect_contains_pointer(ui.max_rect());
        let deltas: Vec<f32> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if over_group || (over_panel && (modifiers.ctrl || modifiers.command)) => {
                        // A line or a page is one mouse notch.
                        let per = match unit {
                            MouseWheelUnit::Point => 1.0,
                            MouseWheelUnit::Line | MouseWheelUnit::Page => 100.0,
                        };
                        Some(delta.y * per)
                    }
                    _ => None,
                })
                .collect()
        });
        let mut zoom = shown;
        for up in deltas {
            // Scrolling up is positive here and negative in the DOM the steps were written for.
            match self.wheel.feed(f64::from(-up.clamp(-120.0, 120.0))) {
                1 => zoom = step_preview_zoom(zoom, ZoomStep::In),
                -1 => zoom = step_preview_zoom(zoom, ZoomStep::Out),
                _ => {}
            }
        }
        if (zoom - shown).abs() > f64::EPSILON {
            self.mode = ZoomMode::Manual(zoom);
        }
    }
}

impl Area for PreviewArea {
    fn id(&self) -> AreaId {
        AreaId::Preview
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.land(ui);
        let shown = self.zoom(ui);
        let (press, group) = view::header(ui, &self.name, self.mode, shown);
        if let Some(press) = press {
            self.press(press, shown);
        }
        self.wheel(ui, group, shown);
        ui.add_space(4.0);
        if view::path_row(ui, &mut self.path) {
            self.open(ui, ctx);
            self.land(ui);
        }
        ui.separator();
        let zoom = self.zoom(ui);
        let loading;
        let page = match &self.shown {
            Shown::Note(note) => Page::Note(note),
            Shown::Loading(_) => {
                loading = format!("Loading {}\u{2026}", self.name);
                Page::Note(&loading)
            }
            Shown::Markdown(doc) => Page::Markdown(doc),
            Shown::Text(text) => Page::Text(text),
            Shown::Image(picture) => Page::Image(picture),
        };
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a zoom between 0.25 and 4"
        )]
        let zoom = zoom as f32;
        if !matches!(page, Page::Note(_)) {
            let rect = ui.available_rect_before_wrap();
            super::remote::phone::showing(ui.ctx(), rect, &self.target);
        }
        view::body(ui, &page, zoom, self.load);
    }
}
