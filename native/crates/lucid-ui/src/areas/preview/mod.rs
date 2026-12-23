// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `preview` area: the Yours, Agent and Ask Lucid tabs, each holding a local markdown, text or
//! image file, with zoom. Pages, drawings and PDFs wait for the web view. See `PORTING.md`.

mod device;
mod doc;
mod gate;
mod markup;
mod menu;
mod pan;
mod tabs;
mod view;

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Button, Event, Id, Key, Modifiers, MouseWheelUnit, Rect, Ui};
use lucid_ui_kit::markdown;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};

use self::device::Device;
use self::doc::{Loaded, Target};
use self::gate::{Gate, Step};
use self::markup::{Markup, Tool};
use self::menu::{Menu, MenuPress};
use self::pan::Pan;
use self::tabs::{Strip, StripPress};
use self::view::{At, Page, Picture, Zoom};
use super::{
    Area, AreaCtx, AreaId, DialogTicket, EngineCall, FileDialog, FileDialogResult, FileFilter,
    ShellEvent,
};
use crate::preview_tabs::{PreviewTab, unquote, upsert_ask_lucid_tab};
use crate::preview_zoom::{
    PreviewWheelSteps, ZoomMode, ZoomStep, preview_layout, step_preview_zoom,
};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(PreviewArea::default())
}

/// Something another area hands the panel to show ([`PreviewArea::offer`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Offer {
    /// A file the agent wrote or opened (the chat stream's `preview-available`). It passes the
    /// curtain first, lands on the Agent tab and never moves the user off another tab.
    Agent {
        /// The file.
        path: String,
        /// The user asked for it (a Figma import): the panel opens on the Agent tab once it
        /// renders, and a toast says why when it does not.
        requested: bool,
    },
    /// The image Ask Lucid just edited: its own tab, opened and shown (`showAskLucidImage`).
    AskLucid {
        /// The saved image.
        path: String,
    },
}

/// The agent looks at or tests its preview; the text for the pill (`preview-activity`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity(pub String);

/// How long the pill stays (`flashPreviewTesting`).
const PILL_S: f64 = 4.5;

/// Which tab is showing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Yours,
    Agent,
    AskLucid,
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

/// What one tab holds.
#[derive(Debug)]
struct Doc {
    /// The target as asked for, unquoted; empty while the tab holds nothing.
    path: String,
    /// The opened local file's name.
    name: String,
    shown: Shown,
    /// Which open this is, so each one starts at the top.
    load: u64,
    mode: ZoomMode,
}

impl Default for Doc {
    fn default() -> Self {
        Self {
            path: String::new(),
            name: String::new(),
            shown: Shown::Note(view::EMPTY.to_owned()),
            load: 0,
            mode: ZoomMode::Fit,
        }
    }
}

impl Doc {
    /// Loads `target` (already unquoted and not empty), fresh from disk even for the same file.
    fn open(&mut self, target: String, load: u64, max_side: usize, ctx: &AreaCtx<'_>) {
        self.load = load;
        self.name.clear();
        let kind = doc::classify(&target);
        self.shown = match kind {
            Target::Blocked => Shown::Note(doc::BLOCKED.to_owned()),
            Target::Remote => Shown::Note(doc::REMOTE.to_owned()),
            Target::Local => {
                doc::label(&target).clone_into(&mut self.name);
                let inbox = Inbox::default();
                let reply_to = Arc::clone(&inbox);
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
        // A target this panel will not load is not held (`showEmpty` clears the tab's path).
        self.path = if kind == Target::Local {
            target
        } else {
            String::new()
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
}

/// The largest texture every GPU egui supports takes, until a frame says more.
const MIN_TEXTURE_SIDE: usize = 2048;

/// The preview panel.
#[derive(Debug)]
pub struct PreviewArea {
    /// The path field.
    field: String,
    tab: Tab,
    yours: Doc,
    agent: Doc,
    /// The Ask Lucid tab, from `upsert_ask_lucid_tab`: none or one.
    ask_tab: Vec<PreviewTab>,
    ask: Doc,
    /// The Agent tab took a file the user has not looked at.
    agent_dot: bool,
    /// Counts opens, over every tab.
    loads: u64,
    wheel: PreviewWheelSteps,
    /// The frame the panel was last drawn in: a gap means it was just opened.
    drawn: Option<u64>,
    /// The tab an offer wants shown when the panel opens.
    reveal: Option<Tab>,
    /// The shown tab took another file, so the path field has to follow.
    sync_field: bool,
    max_side: usize,
    /// The viewport every tab is shown at.
    device: Device,
    menu: Option<Menu>,
    /// The Browse dialog that is open.
    browse: Option<DialogTicket>,
    pan: Pan,
    /// The drawing over the shown tab.
    markup: Markup,
    /// The activity pill and the egui time it goes at, set when it is first drawn.
    pill: Option<(String, Option<f64>)>,
    /// The agent's file behind the curtain; a newer one takes its place.
    gate: Option<Gate>,
}

impl Default for PreviewArea {
    fn default() -> Self {
        Self {
            field: String::new(),
            tab: Tab::default(),
            yours: Doc::default(),
            agent: Doc::default(),
            ask_tab: Vec::new(),
            ask: Doc::default(),
            agent_dot: false,
            loads: 0,
            wheel: PreviewWheelSteps::default(),
            drawn: None,
            reveal: None,
            sync_field: false,
            max_side: MIN_TEXTURE_SIDE,
            device: Device::default(),
            menu: None,
            browse: None,
            pan: Pan::Off,
            markup: Markup::default(),
            pill: None,
            gate: None,
        }
    }
}

impl PreviewArea {
    /// Shows what another area produced.
    pub fn offer(&mut self, offer: Offer, ctx: &AreaCtx<'_>) {
        match offer {
            Offer::Agent { path, requested } => {
                let target = unquote(&path);
                if target.is_empty() {
                    return;
                }
                let mut gate = Gate::new(target, ctx);
                gate.requested = requested;
                self.gate = Some(gate);
            }
            Offer::AskLucid { path } => {
                let target = unquote(&path);
                if target.is_empty() {
                    return;
                }
                self.ask_tab = upsert_ask_lucid_tab(&self.ask_tab, &target);
                self.load(Tab::AskLucid, target, ctx);
                self.bring_up(Tab::AskLucid, ctx);
            }
        }
    }

    /// Lets the agent's file through, or turns it away. Only one the user asked for is missed
    /// out loud.
    fn curtain(&mut self, ctx: &AreaCtx<'_>) {
        let Some(gate) = &mut self.gate else {
            return;
        };
        let step = gate.poll(ctx);
        if matches!(step, Step::Wait) {
            return;
        }
        let Some(Gate {
            path, requested, ..
        }) = self.gate.take()
        else {
            return;
        };
        match step {
            Step::Through => {
                self.load(Tab::Agent, path, ctx);
                if requested {
                    self.bring_up(Tab::Agent, ctx);
                }
            }
            Step::Refused(why) if requested => {
                let toast = ToastOpts::new("Preview unavailable", why).tone(ToastTone::Warn);
                ctx.toast(toast.timeout(6000.0));
            }
            Step::Refused(_) | Step::Wait => {}
        }
    }

    fn doc(&self) -> &Doc {
        match self.tab {
            Tab::Yours => &self.yours,
            Tab::Agent => &self.agent,
            Tab::AskLucid => &self.ask,
        }
    }

    fn doc_mut(&mut self) -> &mut Doc {
        self.doc_of(self.tab)
    }

    fn doc_of(&mut self, tab: Tab) -> &mut Doc {
        match tab {
            Tab::Yours => &mut self.yours,
            Tab::Agent => &mut self.agent,
            Tab::AskLucid => &mut self.ask,
        }
    }

    /// Loads `target` into `tab`.
    fn load(&mut self, tab: Tab, target: String, ctx: &AreaCtx<'_>) {
        self.loads += 1;
        let (load, max_side) = (self.loads, self.max_side);
        self.doc_of(tab).open(target, load, max_side, ctx);
        if tab == self.tab {
            self.sync_field = true;
            self.pan = Pan::Off;
            // A file that loads in front of you starts with a clean layer.
            if !self.doc().path.is_empty() {
                self.markup.clear();
            }
        } else if tab == Tab::Agent {
            // A background load badges the tab instead of taking the view.
            self.agent_dot = true;
        }
    }

    /// Shows `tab` and opens the panel.
    fn bring_up(&mut self, tab: Tab, ctx: &AreaCtx<'_>) {
        self.switch(tab);
        self.reveal = Some(tab);
        ctx.open(AreaId::Preview);
    }

    /// Puts the shown tab's file in the path field.
    fn follow(&mut self) {
        let doc = match self.tab {
            Tab::Yours => &self.yours,
            Tab::Agent => &self.agent,
            Tab::AskLucid => &self.ask,
        };
        self.field.clone_from(&doc.path);
    }

    fn switch(&mut self, tab: Tab) {
        self.tab = tab;
        self.pan = Pan::Off;
        if tab == Tab::Agent {
            self.agent_dot = false;
        }
        self.follow();
        self.sync_field = false;
    }

    /// Yours if it holds a file, else the agent's if that does, else yours.
    fn default_tab(&self) -> Tab {
        if self.yours.path.is_empty() && !self.agent.path.is_empty() {
            Tab::Agent
        } else {
            Tab::Yours
        }
    }

    fn close_ask(&mut self) {
        self.ask_tab.clear();
        self.ask = Doc::default();
        if self.tab == Tab::AskLucid {
            self.switch(self.default_tab());
        }
    }

    /// The conversation ended: its Agent tab goes, the user's own stays (`resetAgentPreviewLane`).
    fn drop_agent(&mut self) {
        self.gate = None;
        self.agent = Doc::default();
        self.agent_dot = false;
        if self.tab == Tab::Agent {
            self.switch(self.default_tab());
        }
    }

    /// The zoom on screen. No native document reports a size of its own, so "Fit" is what
    /// [`preview_layout`] picks without one. A device frame shows the picked zoom on top of its
    /// own fit (`shownPreviewZoom`).
    fn zoom(&self, ui: &Ui) -> f64 {
        let mode = self.doc().mode;
        if self.device != Device::Desktop {
            return match mode {
                ZoomMode::Manual(zoom) => zoom,
                _ => 1.0,
            };
        }
        let size = ui.available_size();
        preview_layout(f64::from(size.x), f64::from(size.y), None, mode).zoom
    }

    /// The shown document, in a device's frame when one is picked, under the markup layer.
    fn body(&self, ui: &mut Ui, markup: &mut Markup) {
        let zoom = self.zoom(ui);
        let doc = self.doc();
        let loading;
        let page = match &doc.shown {
            Shown::Note(note) => Page::Note(note),
            Shown::Loading(_) => {
                loading = format!("Loading {}\u{2026}", doc.name);
                Page::Note(&loading)
            }
            Shown::Markdown(markdown) => Page::Markdown(markdown),
            Shown::Text(text) => Page::Text(text),
            Shown::Image(picture) => Page::Image(picture),
        };
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a zoom between 0.25 and 4"
        )]
        let zoom = zoom as f32;
        match self.device.size() {
            Some(size) if !matches!(page, Page::Note(_)) => {
                let scale = device::scale(ui.available_size(), size, zoom);
                let at = At {
                    device: Some(size.x),
                    pan: self.pan,
                };
                device::frame(ui, size, scale, self.pan, |ui| {
                    let surface = ui.max_rect();
                    view::body(ui, &page, scale, doc.load, at);
                    markup.show(ui, surface, scale);
                });
            }
            _ => {
                let at = At {
                    device: None,
                    pan: self.pan,
                };
                let surface = ui.available_rect_before_wrap();
                view::body(ui, &page, zoom, doc.load, at);
                if !matches!(page, Page::Note(_)) {
                    markup.show(ui, surface, zoom);
                }
            }
        }
    }

    fn press(&mut self, press: Zoom, shown: f64) {
        self.doc_mut().mode = match press {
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
            self.doc_mut().mode = ZoomMode::Manual(zoom);
        }
    }

    /// Asks for the native file picker (`browsePreviewFile`).
    fn browse(&mut self, ctx: &AreaCtx<'_>) {
        if self.browse.is_some() {
            return;
        }
        let previewable = [
            "html", "htm", "svg", "md", "png", "jpg", "jpeg", "gif", "pdf",
        ];
        self.browse = Some(ctx.file_dialog(FileDialog::PickFile {
            title: "Open a file to preview".to_owned(),
            filters: vec![
                FileFilter::new("Previewable", previewable),
                FileFilter::new("All files", ["*"]),
            ],
        }));
    }

    /// Takes the answer of the file picker, whether or not the panel is still shown.
    fn picked(&mut self, ctx: &AreaCtx<'_>) {
        let Some(result) = self.browse.and_then(|t| ctx.dialog_result(t)) else {
            return;
        };
        self.browse = None;
        match result {
            FileDialogResult::Picked(path) => {
                // Your pick lands on your own tab (`openPreviewFile`).
                self.bring_up(Tab::Yours, ctx);
                self.load(Tab::Yours, path.to_string_lossy().into_owned(), ctx);
            }
            FileDialogResult::Failed(why) => ctx.toast(
                ToastOpts::new(
                    "Couldn't open the file picker",
                    format!("{why}. Paste a path above instead."),
                )
                .tone(ToastTone::Warn)
                .timeout(3400.0),
            ),
            FileDialogResult::Cancelled => {}
        }
    }

    /// The activity pill, above the page and not over it: a web view covers what egui draws there.
    fn pill(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        let Some((label, until)) = &mut self.pill else {
            return;
        };
        let left = *until.get_or_insert(now + PILL_S) - now;
        if left <= 0.0 {
            self.pill = None;
            return;
        }
        view::pill(ui, ctx.palette(), label);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }

    /// The tab strip.
    fn strip(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let strip = Strip {
            current: self.tab,
            agent_dot: self.agent_dot,
            ask: self.ask_tab.first(),
        };
        let mut pan = self.pan;
        let can_pan = !self.doc().path.is_empty();
        let press = tabs::show(ui, &strip, ctx.palette(), |ui| {
            let on = pan == Pan::On;
            let label = if on { "Panning \u{b7} Esc" } else { "Pan" };
            let button = ui.add_enabled(can_pan, Button::new(label).selected(on));
            let button = tooltip(
                button,
                "Grab and drag the preview to pan a zoomed or oversized page. Escape returns to \
                 page interaction; arrow keys also pan.",
            );
            if pan == Pan::Left {
                button.request_focus();
                pan = Pan::Off;
            }
            if button.clicked() {
                pan = if on { Pan::Off } else { Pan::On };
            }
        });
        // Pan and drawing both take the drag, so turning one on puts the other down.
        if pan == Pan::On && self.pan != Pan::On {
            self.markup.tool = Tool::Off;
        }
        self.pan = pan;
        match press {
            Some(StripPress::Show(tab)) => self.switch(tab),
            Some(StripPress::CloseAsk) => self.close_ask(),
            Some(StripPress::CopyPath) => {
                ui.ctx().copy_text(self.ask.path.clone());
                let toast = ToastOpts::new("Path copied", self.ask.path.clone());
                ctx.toast(toast.timeout(2600.0));
            }
            None => {}
        }
    }
}

impl Area for PreviewArea {
    fn id(&self) -> AreaId {
        AreaId::Preview
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.picked(ctx);
        self.curtain(ctx);
    }

    /// Draws nothing. The shell calls it every frame, shown or not, which is where a probe that
    /// waits gets its repaint and a load learns the texture limit.
    fn titlebar_chip_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.max_side = ui.input(|i| i.max_texture_side);
        if let Some(wait) = self.gate.as_ref().and_then(|g| g.due_in(ctx.time())) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if matches!(event, ShellEvent::SessionReset) {
            self.drop_agent();
        } else if let Some(offer) = event.get::<Offer>() {
            self.offer(offer.clone(), ctx);
        } else if let Some(Activity(label)) = event.get() {
            // Only an open panel shows it: `opened` clears what arrived while it was closed.
            let label = if label.is_empty() {
                "Reviewing the preview"
            } else {
                label
            };
            self.pill = Some((label.to_owned(), None));
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.max_side = ui.input(|i| i.max_texture_side);
        let frame = ui.ctx().cumulative_frame_nr();
        let opened = self.drawn.is_none_or(|last| frame.saturating_sub(last) > 1);
        self.drawn = Some(frame);
        let field_id = Id::unique("lucid-preview-path");
        // What an offer asked to show matters only to a panel that was closed.
        let wanted = self.reveal.take();
        if opened {
            self.pill = None;
            self.switch(wanted.unwrap_or_else(|| self.default_tab()));
            if self.tab == Tab::Yours && self.yours.path.is_empty() {
                ui.memory_mut(|m| m.request_focus(field_id));
            }
        }
        if self.pan == Pan::On && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.pan = Pan::Left;
        }
        if ui.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, Event::WindowFocused(false)))
        }) {
            self.pan = Pan::Off;
        }
        // An agent load never eats a path the user is typing.
        if self.sync_field && !ui.memory(|m| m.has_focus(field_id)) {
            self.follow();
        }
        self.sync_field = false;
        self.doc_mut().land(ui);
        let shown = self.zoom(ui);
        let mut picked = self.device;
        let (menu, markup) = (&mut self.menu, &mut self.markup);
        let armed = markup.tool;
        let mut chosen = None;
        let doc = match self.tab {
            Tab::Yours => &self.yours,
            Tab::Agent => &self.agent,
            Tab::AskLucid => &self.ask,
        };
        let (press, group) = view::header(ui, &doc.name, doc.mode, shown, |ui| {
            chosen = menu::show(ui, menu, markup);
            device::button(ui, &mut picked, menu);
        });
        self.device = picked;
        if self.markup.tool != armed && self.markup.tool != Tool::Off {
            self.pan = Pan::Off;
        }
        match chosen {
            Some(MenuPress::Browse) => self.browse(ctx),
            None => {}
        }
        if let Some(press) = press {
            self.press(press, shown);
        }
        self.wheel(ui, group, shown);
        ui.add_space(4.0);
        self.strip(ui, ctx);
        ui.add_space(4.0);
        if view::path_row(ui, field_id, &mut self.field) {
            let target = unquote(&self.field);
            if !target.is_empty() {
                // A file you open always lands on your own tab (`openPreviewFile`).
                self.switch(Tab::Yours);
                self.field.clone_from(&target);
                self.load(Tab::Yours, target, ctx);
                self.sync_field = false;
            }
        }
        self.doc_mut().land(ui);
        ui.separator();
        self.pill(ui, ctx);
        let mut markup = std::mem::take(&mut self.markup);
        self.body(ui, &mut markup);
        self.markup = markup;
    }
}
