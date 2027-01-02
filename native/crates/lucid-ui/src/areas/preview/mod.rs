// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `preview` area: the Yours, Agent and Ask Lucid tabs. Markdown, text and pictures are drawn
//! here; pages, drawings, PDFs and approved sites are shown by the system web view. See `PORTING.md`.

mod capture;
mod capture_audit;
mod desktop;
mod device;
mod doc;
mod gate;
mod local;
mod markup;
mod menu;
mod notice;
mod pan;
mod pick;
mod pick_doc;
mod relay;
mod tabs;
mod tool;
mod view;
mod web;

pub use desktop::{Desktop, PathCall, place_of};
pub use local::set_engine_port;
pub use pick::PickedElement;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use egui::{Color32, Event, Id, Key, Modifiers, MouseWheelUnit, Rect, Response, Ui, Vec2};
use lucid_ui_kit::markdown;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use lucid_webview::sandbox::LOCAL_SERVER_SANDBOX;
use lucid_webview::views::Source;

use self::capture::Capture as FrameCapture;
use self::device::Device;
use self::doc::{Loaded, Target};
use self::gate::{Gate, Step};
use self::local::{Check, Checked, LockWatch, Server};
use self::markup::{Markup, Tool};
use self::menu::{Menu, MenuPress};
use self::pan::Pan;
use self::pick::Pick;
use self::relay::Relay;
use self::tabs::{Strip, StripPress};
use self::tool::{Glyph, Tool as Button};
use self::view::{At, Page, Picture, Row, RowPress, Zoom};
use self::web::{For, Signal, WebPage};
use super::fleet::MainMoved;
use super::{
    Area, AreaCtx, AreaId, DialogTicket, EngineCall, FileDialog, FileDialogResult, FileFilter,
    ShellEvent,
};
use crate::guides::external::link_request;
use crate::preview_tabs::{
    PreviewKind, PreviewTab, preview_path_kind, unquote, upsert_ask_lucid_tab,
};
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
    /// A file the user asked for, a link in an answer: the user's tab, opened and shown (`openPreviewFile`).
    Open {
        /// The file, as the engine resolved it.
        path: String,
    },
}

/// The agent looks at or tests its preview; the text for the pill (`preview-activity`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity(pub String);

/// A photograph of the preview for the conversation, as a PNG data URL (`screenshotPreviewToChat`).
#[derive(Clone, PartialEq, Eq)]
pub struct Screenshot(pub String);

/// Without the picture.
impl std::fmt::Debug for Screenshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Screenshot({} bytes)", self.0.len())
    }
}

/// `PREVIEW_MUTE_KEY`.
const MUTE_KEY: &str = "lucid.previewMuted";
/// `volumeOff` (`icons.ts`); the kit's table does not have it.
const VOLUME_OFF: &str = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M5 9.5h3l4-3v11l-4-3H5z\"/><path d=\"M15.5 9.8l4.4 4.4\"/><path d=\"M19.9 9.8l-4.4 4.4\"/></svg>";
/// `PICK_SVG` (`preview_pick_ui.ts`).
const PICK_SVG: &str = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M14.5 4.5H6A1.5 1.5 0 0 0 4.5 6v8.5\"/><path d=\"M4.5 18v.5A1.5 1.5 0 0 0 6 20h.5\"/><path d=\"M18 4.5h.5A1.5 1.5 0 0 1 20 6v.5\"/><path d=\"M11 11l8.5 3.3-3.7 1.4-1.4 3.7z\"/></svg>";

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
    /// A web document that is fetched once its tab shows: no web view starts before that. With the
    /// page it replaces.
    Waiting(Option<Box<WebPage>>),
    /// The agent's server on this computer, until the user presses Open.
    Ask(Box<Server>),
    /// A server on this computer on its way through [`local::Check`], with the page it replaces.
    Checking(Box<Check>, Option<Box<WebPage>>),
    /// Being fetched, with the page it replaces.
    Loading(Inbox, Option<Box<WebPage>>),
    Web(Box<WebPage>),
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
    /// The plain wheel zooms.
    wheel_zoom: bool,
}

impl Default for Doc {
    fn default() -> Self {
        Self {
            path: String::new(),
            name: String::new(),
            shown: Shown::Note(view::EMPTY.to_owned()),
            load: 0,
            mode: ZoomMode::Fit,
            wheel_zoom: false,
        }
    }
}

impl Doc {
    /// Loads `target` (already unquoted and not empty), fresh from disk even for the same file. What
    /// needs the web view waits until the tab shows.
    fn open(&mut self, target: String, load: u64, max_side: usize, web: Web, ctx: &AreaCtx<'_>) {
        self.load = load;
        self.name.clear();
        let old = match std::mem::replace(&mut self.shown, Shown::Waiting(None)) {
            Shown::Web(page) => Some(page),
            Shown::Loading(_, old) | Shown::Checking(_, old) | Shown::Waiting(old) => old,
            _ => None,
        };
        let kind = doc::classify(&target);
        let shown = match kind {
            Target::Blocked => Shown::Note(doc::BLOCKED.to_owned()),
            Target::Remote if web == Web::None => Shown::Note(doc::REMOTE.to_owned()),
            Target::Remote => {
                target.clone_into(&mut self.name);
                Shown::Waiting(old)
            }
            Target::Local => {
                doc::label(&target).clone_into(&mut self.name);
                if web == Web::Yes && web_kind(&target).is_some() {
                    Shown::Waiting(old)
                } else {
                    let inbox = Inbox::default();
                    let reply_to = Arc::clone(&inbox);
                    ctx.engine().call(
                        EngineCall::get(lucid_api::workspace::preview_file_path(&target)),
                        Box::new(move |r| {
                            let loaded = match r {
                                Ok(body) => doc::load(&body, max_side),
                                Err(e) => {
                                    Loaded::Message(format!("Can't preview this file - {e}."))
                                }
                            };
                            *reply_to.lock().unwrap_or_else(PoisonError::into_inner) = Some(loaded);
                        }),
                    );
                    Shown::Loading(inbox, None)
                }
            }
        };
        self.shown = shown;
        // A target this panel will not load is not held (`showEmpty` clears the tab's path).
        self.path = if matches!(self.shown, Shown::Note(_)) {
            String::new()
        } else {
            target
        };
    }

    /// Fetches a web document that waited for its tab. `own` is this window's engine port.
    fn fetch(&mut self, own: Option<u16>, ctx: &AreaCtx<'_>) {
        let Shown::Waiting(old) = &mut self.shown else {
            return;
        };
        let old = old.take();
        if let Some(server) = local::server(&self.path) {
            self.shown = Shown::Checking(Box::new(Check::new(server, own, ctx)), old);
            return;
        }
        let inbox = Inbox::default();
        match web_kind(&self.path) {
            Some(kind) if doc::classify(&self.path) == Target::Local => {
                web::fetch(&self.path, kind, ctx, &inbox);
            }
            _ => web::fetch_remote(&self.path, ctx, &inbox),
        }
        self.shown = Shown::Loading(inbox, old);
    }

    fn land(&mut self, ui: &Ui, desktop: Option<&Desktop>, own: Option<u16>, ctx: &AreaCtx<'_>) {
        let (loaded, old) = match &mut self.shown {
            Shown::Loading(inbox, old) => {
                let Some(loaded) = inbox.lock().unwrap_or_else(PoisonError::into_inner).take()
                else {
                    return;
                };
                (loaded, old.take())
            }
            Shown::Checking(check, old) => {
                let loaded = match check.poll(own, ctx) {
                    Checked::Wait => {
                        if let Some(wait) = check.due_in(ctx.time()) {
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
                        }
                        return;
                    }
                    Checked::Ready => Loaded::Page(Source::Remote {
                        url: check.server.url.clone(),
                        sandbox: LOCAL_SERVER_SANDBOX,
                    }),
                    Checked::NotApproved => web::not_approved(&self.path),
                    Checked::Refused(why) => {
                        Loaded::Message(format!("Can't preview that - {why}."))
                    }
                    Checked::Down(why) => Loaded::Message(format!(
                        "Can't preview that - {why}. Start the server, then press Reload."
                    )),
                };
                (loaded, old.take())
            }
            _ => return,
        };
        self.shown = match loaded {
            Loaded::Markdown(doc) => Shown::Markdown(doc),
            Loaded::Text(text) => Shown::Text(text),
            Loaded::Image(pixels) => Shown::Image(Picture(ui.ctx().load_texture(
                "lucid-preview",
                pixels,
                doc::PICTURE_SAMPLING,
            ))),
            Loaded::Page(source) => match (old, desktop.and_then(|d| d.views.as_ref())) {
                (Some(page), _) => Shown::Web(Box::new(page.load(source))),
                (None, Some(views)) => Shown::Web(Box::new(WebPage::open(views, source))),
                (None, None) => Shown::Note(doc::REMOTE.to_owned()),
            },
            Loaded::Message(note) => Shown::Note(note),
        };
    }

    /// Holds no page and is not about to: there is nothing to pick from.
    fn ends_pick(&self) -> bool {
        !matches!(
            self.shown,
            Shown::Web(_) | Shown::Waiting(_) | Shown::Loading(..) | Shown::Checking(..)
        )
    }

    fn page(&mut self) -> Option<&mut WebPage> {
        match &mut self.shown {
            Shown::Web(page) => Some(page),
            _ => None,
        }
    }

    /// Whether a page of a server on this computer runs here, also one that waits to be replaced.
    fn runs_local(&self) -> bool {
        match &self.shown {
            Shown::Web(page) => page.local,
            Shown::Loading(_, old) | Shown::Checking(_, old) | Shown::Waiting(old) => {
                old.as_ref().is_some_and(|page| page.local)
            }
            _ => false,
        }
    }

    /// Closes that page. Its tab checks again; what was to replace it still comes.
    fn close_local(&mut self) {
        match &mut self.shown {
            Shown::Loading(_, old) | Shown::Checking(_, old) => *old = None,
            _ => self.shown = Shown::Waiting(None),
        }
    }

    /// There is something on screen to photograph or draw on.
    fn is_drawn(&self) -> bool {
        matches!(
            self.shown,
            Shown::Web(_) | Shown::Markdown(_) | Shown::Text(_) | Shown::Image(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MuteState {
    Muted,
    Sounding,
}

/// Whether this build can show web content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Web {
    Yes,
    None,
}

/// The kind of `target` if the web view shows it.
fn web_kind(target: &str) -> Option<PreviewKind> {
    preview_path_kind(target)
        .filter(|k| matches!(k, PreviewKind::Html | PreviewKind::Svg | PreviewKind::Pdf))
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
    /// What the app gives this panel, as of the last frame.
    desktop: Option<Desktop>,
    relay: Relay,
    /// Where the page was last drawn.
    page_rect: Rect,
    /// A photograph of what egui drew, on its way.
    capture: Capture,
    /// The agent's page is photographed for its `preview_screenshot` at this egui time.
    shoot_at: Option<f64>,
    /// The link a page asked to open.
    link: Option<(String, ToastAction)>,
    /// The tab row had no room for "+" and "-".
    tight: bool,
    pick: Pick,
    frames: FrameCapture,
    /// Pages play silently; read from the preferences when the panel first draws.
    muted: Option<bool>,
    /// This window's engine port.
    engine_port: Option<u16>,
    /// The origins the user let the agent show, in this conversation.
    allowed: BTreeSet<String>,
    lock: LockWatch,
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
            desktop: None,
            relay: Relay::default(),
            page_rect: Rect::NOTHING,
            capture: Capture::default(),
            shoot_at: None,
            link: None,
            tight: false,
            pick: Pick::default(),
            frames: FrameCapture::default(),
            muted: None,
            engine_port: None,
            allowed: BTreeSet::new(),
            lock: LockWatch::default(),
        }
    }
}

/// Where a photograph of the window lands, as PNG.
type Capture = Arc<Mutex<Option<Result<Vec<u8>, String>>>>;

/// One question about a link at a time.
const LINK_TOAST: &str = "lucid-preview-link";
/// How long a page gets to paint before the agent's photograph (`LANE_SHOT_PAINT_MS`).
const PAINT_S: f64 = 0.9;
/// The largest preview photograph the agent's tool is sent.
const SHOT_MAX: usize = 16 * 1024 * 1024;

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
            Offer::Open { path } => {
                self.load(Tab::Yours, path, ctx);
                self.bring_up(Tab::Yours, ctx);
            }
        }
    }

    /// Lets the agent's file through, or turns it away. Only one the user asked for is missed
    /// out loud.
    fn curtain(&mut self, ctx: &AreaCtx<'_>) {
        let web = self.web();
        let Some(gate) = &mut self.gate else {
            return;
        };
        let step = gate.poll(web, ctx);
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
        // Picking goes on over the new load; a capture cannot.
        if self.pick.tab() == Some(tab) {
            self.pick.reloading();
        }
        if self.frames.forget(tab) {
            FrameCapture::interrupted(ctx);
        }
        self.loads += 1;
        let (load, max_side, web) = (self.loads, self.max_side, self.web());
        self.doc_of(tab).open(target, load, max_side, web, ctx);
        if tab == Tab::Agent {
            self.hold_back();
        }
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

    /// The agent may not open a server on this computer by itself: nothing is asked or loaded
    /// before the user's press.
    fn hold_back(&mut self) {
        let doc = &mut self.agent;
        if !matches!(doc.shown, Shown::Waiting(_) | Shown::Checking(..))
            || !local::points_here(&doc.path)
        {
            return;
        }
        match local::server(&doc.path) {
            Some(server) if self.allowed.contains(server.origin()) => {}
            Some(server) => doc.shown = Shown::Ask(Box::new(server)),
            None => {
                doc.shown = Shown::Note(
                    "Can't preview that - it names this computer in a way the agent may not open."
                        .to_owned(),
                );
            }
        }
    }

    fn web(&self) -> Web {
        match &self.desktop {
            Some(Desktop { views: Some(_), .. }) => Web::Yes,
            _ => Web::None,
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

    /// Every tab's page gives the keyboard back; a hidden one would take it again when the window
    /// next comes to the front.
    fn blur_pages(&self) {
        for tab in [Tab::Yours, Tab::Agent, Tab::AskLucid] {
            if let Some(page) = self.page_of(tab) {
                page.view.blur();
            }
        }
    }

    fn switch(&mut self, tab: Tab) {
        if tab != self.tab {
            self.blur_pages();
        }
        if self.pick.tab().is_some_and(|picked| picked != tab) {
            self.stop_pick();
        }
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
        self.frames.forget(Tab::AskLucid);
        self.ask_tab.clear();
        self.ask = Doc::default();
        if self.tab == Tab::AskLucid {
            self.switch(self.default_tab());
        }
    }

    /// The conversation ended: its Agent tab goes, the user's own stays (`resetAgentPreviewLane`).
    fn drop_agent(&mut self) {
        self.gate = None;
        self.allowed.clear();
        self.frames.forget(Tab::Agent);
        self.agent = Doc::default();
        self.agent_dot = false;
        if self.tab == Tab::Agent {
            self.switch(self.default_tab());
        }
    }

    fn doc_at(&self, tab: Tab) -> &Doc {
        match tab {
            Tab::Yours => &self.yours,
            Tab::Agent => &self.agent,
            Tab::AskLucid => &self.ask,
        }
    }

    /// CUI lockdown turned on closes the pages of local servers: their tabs check again, and are
    /// then refused.
    fn watch_lock(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let tabs = [Tab::Yours, Tab::Agent, Tab::AskLucid];
        if !tabs.iter().any(|t| self.doc_at(*t).runs_local()) {
            self.lock = LockWatch::default();
            return;
        }
        if !self.lock.locked(ui, ctx) {
            return;
        }
        for tab in tabs {
            if self.doc_at(tab).runs_local() {
                self.frames.forget(tab);
                self.doc_of(tab).close_local();
            }
        }
        ui.ctx().request_repaint();
    }

    fn page_of(&self, tab: Tab) -> Option<&WebPage> {
        match &self.doc_at(tab).shown {
            Shown::Web(page) => Some(page),
            _ => None,
        }
    }

    fn stop_pick(&mut self) {
        let mut pick = std::mem::take(&mut self.pick);
        pick.stop(pick.tab().and_then(|t| self.page_of(t)));
        self.pick = pick;
    }

    /// The Pick button and Ctrl+Shift+C.
    fn toggle_pick(&mut self, now: f64, ctx: &AreaCtx<'_>) {
        if self.pick.on() {
            self.stop_pick();
            return;
        }
        // What lies over the page would take the pointer.
        self.pan = Pan::Off;
        self.markup.tool = Tool::Off;
        let mut pick = std::mem::take(&mut self.pick);
        let page = self.page_of(self.tab);
        if page.is_none() && self.doc().is_drawn() {
            pick::not_pickable(ctx);
        } else {
            pick.start(self.tab, page, now, ctx);
        }
        self.pick = pick;
    }

    fn set_muted(&mut self, on: MuteState, ctx: &AreaCtx<'_>) {
        let on = on == MuteState::Muted;
        self.muted = Some(on);
        // What is in memory holds for this run; the store says itself when it cannot write.
        let _ = ctx.prefs().set(MUTE_KEY, if on { "1" } else { "0" });
    }

    /// The zoom on screen: "Fit" is what [`preview_layout`] picks, which only shrinks a page that
    /// reports a size of its own. A device frame shows the picked zoom on top of its own fit
    /// (`shownPreviewZoom`).
    fn zoom(&self) -> f64 {
        let doc = self.doc();
        if self.device != Device::Desktop {
            return match doc.mode {
                ZoomMode::Manual(zoom) => zoom,
                _ => 1.0,
            };
        }
        let room = self.page_rect.size().max(Vec2::ZERO);
        match &doc.shown {
            Shown::Web(page) => page.layout(room, doc.mode).zoom,
            _ => preview_layout(f64::from(room.x), f64::from(room.y), None, doc.mode).zoom,
        }
    }

    /// The shown document, in a device's frame when one is picked, under the markup layer.
    fn body(&mut self, ui: &mut Ui, markup: &mut Markup, ctx: &AreaCtx<'_>) {
        let room = ui.available_rect_before_wrap();
        self.page_rect = room;
        let zoom = self.zoom();
        let (device, pan) = (self.device, self.pan);
        let color = |name| ctx.palette().color(name).unwrap_or(Color32::GRAY);
        let doc = self.doc_mut();
        let loading;
        let page = match &mut doc.shown {
            Shown::Web(web) => {
                web.lay_out(room.size(), device, doc.mode, color("bg-0"));
                web.pan(pan == Pan::On);
                if markup.is_idle() {
                    web.still = None;
                }
                let Some(still) = &web.still else {
                    if !markup.is_idle() {
                        web.shoot(For::Markup);
                    }
                    web.show(ui, &doc.name, color("txt-3"));
                    return;
                };
                view::still(ui, still, room);
                markup.show(ui, room, 1.0);
                return;
            }
            Shown::Note(note) => Page::Note(note),
            Shown::Ask(_) => Page::Note(""),
            Shown::Loading(..) | Shown::Checking(..) | Shown::Waiting(_) => {
                loading = if doc::classify(&doc.path) == Target::Remote {
                    format!("Checking whether {} is approved to load\u{2026}", doc.name)
                } else {
                    format!("Loading {}\u{2026}", doc.name)
                };
                Page::Note(&loading)
            }
            Shown::Markdown(markdown) => Page::Markdown(markdown),
            Shown::Text(text) => Page::Text(text),
            Shown::Image(picture) => Page::Image(picture),
        };
        let load = doc.load;
        // A local file drawn here is in the window's picture, so it can go to a phone.
        if !matches!(page, Page::Note(_)) && doc::classify(&doc.path) == Target::Local {
            super::remote::phone::showing(ui.ctx(), room, &doc.path);
        }
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a zoom between 0.25 and 4"
        )]
        let zoom = zoom as f32;
        match device.size() {
            Some(size) if !matches!(page, Page::Note(_)) => {
                let scale = device::scale(ui.available_size(), size, zoom);
                let at = At {
                    device: Some(size.x),
                    pan,
                };
                device::frame(ui, size, scale, pan, |ui| {
                    let surface = ui.max_rect();
                    view::body(ui, &page, scale, load, at);
                    markup.show(ui, surface, scale);
                });
            }
            _ => {
                let at = At { device: None, pan };
                view::body(ui, &page, zoom, load, at);
                if !matches!(page, Page::Note(_)) {
                    markup.show(ui, room, zoom);
                }
            }
        }
    }

    /// Reads what the pages sent, on every tab.
    fn pages(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        for tab in [Tab::Yours, Tab::Agent, Tab::AskLucid] {
            let Some(page) = self.doc_of(tab).page() else {
                continue;
            };
            for signal in page.signals() {
                self.signal(tab, signal, now, ui, ctx);
            }
        }
    }

    /// What Pick element, "Capture frames" and the agent's tools hear from a page; gives back what
    /// is not theirs.
    fn tool_signal(
        &mut self,
        tab: Tab,
        signal: Signal,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
    ) -> Option<Signal> {
        let shown = tab == self.tab;
        let now = ui.input(|i| i.time);
        match signal {
            Signal::Escape if shown && self.pick.on() => {
                let mut pick = std::mem::take(&mut self.pick);
                pick.escape(self.page_of(tab));
                self.pick = pick;
            }
            Signal::PickExit if self.pick.tab() == Some(tab) => self.stop_pick(),
            Signal::PickToggle if shown => self.toggle_pick(now, ctx),
            Signal::Picked(detail, at) if shown => {
                let mut pick = std::mem::take(&mut self.pick);
                if let Some(page) = self.doc_of(tab).page() {
                    pick.selected(tab, &detail, at, page, ctx);
                }
                self.pick = pick;
            }
            Signal::Shot(For::Pick, png) => self.pick.shot(ui, png),
            Signal::TooLarge => self.frames.too_large(tab, ctx),
            Signal::Copied(text) => ui.ctx().copy_text(text),
            Signal::Refused => {
                if let Some(page) = self.doc_of(tab).page() {
                    page.refused = true;
                }
            }
            Signal::Answer(id, result) => {
                // A capture's reply can be tens of megabytes: it is handed on, not copied.
                let captured = id.starts_with("cap-");
                let mut pick = std::mem::take(&mut self.pick);
                let mut frames = std::mem::take(&mut self.frames);
                let mut result = Some(result);
                if let Some(page) = self.page_of(tab) {
                    if captured {
                        if let Some(result) = result.take() {
                            frames.answered(tab, &id, result, page, ui, ctx);
                        }
                    } else if let Some(answer) = &result
                        && pick.answered(tab, &id, answer, page, ctx)
                    {
                        result = None;
                    }
                }
                (self.pick, self.frames) = (pick, frames);
                if let Some(result) = result
                    && tab == Tab::Agent
                    && self.relay.answered(&id, &result, self.device, ctx)
                {
                    self.shoot_at = Some(now + PAINT_S);
                }
            }
            other => return Some(other),
        }
        None
    }

    fn signal(&mut self, tab: Tab, signal: Signal, now: f64, ui: &Ui, ctx: &AreaCtx<'_>) {
        let shown = tab == self.tab;
        let Some(signal) = self.tool_signal(tab, signal, ui, ctx) else {
            return;
        };
        match signal {
            Signal::Loaded => {
                let mut pick = std::mem::take(&mut self.pick);
                if let Some(page) = self.doc_of(tab).page() {
                    page.loaded = true;
                    pick.reloaded(tab, page);
                }
                self.pick = pick;
                let on = self.doc_of(tab).wheel_zoom;
                self.wheel_mode(tab, on);
                if tab == Tab::Agent {
                    self.shoot_at = Some(now + PAINT_S);
                }
            }
            Signal::Closed => {
                if self.pick.tab() == Some(tab) {
                    self.pick.stop(None);
                }
                self.frames.forget(tab);
                // Its panel was put away; it loads again when the tab shows next.
                self.doc_of(tab).shown = Shown::Waiting(None);
            }
            Signal::Failed(why) => {
                self.doc_of(tab).shown = Shown::Note(format!("Can't show this page - {why}."));
            }
            Signal::Wheel(pixels) if shown => self.wheel_by(&[pixels]),
            Signal::Escape if shown && self.pan == Pan::On => self.pan = Pan::Left,
            Signal::Shot(For::Chat, png) => Self::to_chat(png, ctx),
            Signal::Shot(For::Agent, png) => {
                // Without one the tool says that there is no screenshot.
                if let Some(png) = png.ok().filter(|p| p.len() <= SHOT_MAX) {
                    let body = serde_json::json!({ "png": data_url(&png) }).to_string();
                    let call = EngineCall::post("/api/preview/shot-cache", body);
                    ctx.engine().call(call, Box::new(|_| {}));
                }
            }
            Signal::Shot(For::Markup, png) => {
                let still = png.and_then(|png| view::upload(ui, &png));
                match (still, self.doc_of(tab).page()) {
                    (Ok(still), Some(page)) => page.still = Some(still),
                    (Err(why), _) => {
                        self.markup.tool = Tool::Off;
                        let why = format!("The page could not be photographed: {why}.");
                        let toast = ToastOpts::new("Can't draw on this page", why);
                        ctx.toast(toast.tone(ToastTone::Warn).timeout(5000.0));
                    }
                    _ => {}
                }
            }
            Signal::LocalLink(href) if shown => {
                let what = format!(
                    "\"{href}\" points beside this page. Preview shows one file: open that one by its path."
                );
                let toast = ToastOpts::new("Preview didn't follow this link", what);
                ctx.dismiss_toast(LINK_TOAST);
                ctx.toast(toast.key(LINK_TOAST).tone(ToastTone::Warn).timeout(6000.0));
                // A question about another link went with it.
                self.link = None;
            }
            Signal::Link(message) if shown => {
                if let Some(request) = link_request(&message) {
                    let open = ToastAction::new("Open in browser");
                    ctx.dismiss_toast(LINK_TOAST);
                    ctx.toast(
                        request
                            .toast
                            .key(LINK_TOAST)
                            .action(open.clone())
                            .action(ToastAction::new("Cancel")),
                    );
                    self.link = Some((request.url, open));
                }
            }
            _ => {}
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    fn wheel_mode(&mut self, tab: Tab, on: bool) {
        let doc = self.doc_of(tab);
        doc.wheel_zoom = on;
        if let Some(page) = doc.page() {
            let mut mode = serde_json::Map::new();
            mode.insert("enabled".to_owned(), on.into());
            page.view.post("preview-zoom-mode", mode);
        }
    }

    /// The agent's tools on its own page, whichever tab shows.
    fn agent_tools(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        if self.agent.path.is_empty() {
            return;
        }
        let load = self.agent.load;
        if let Some(command) = self.relay.poll(ui, ctx, self.device, load) {
            if matches!(self.agent.shown, Shown::Waiting(_)) {
                self.agent.fetch(self.engine_port, ctx);
            }
            match &self.agent.shown {
                Shown::Web(page) if page.loaded => {
                    page.view.post("inspect", command.message());
                    self.relay.sent(command, now);
                }
                Shown::Web(_) | Shown::Loading(..) | Shown::Checking(..) => {
                    self.relay.hold(command, now, load);
                }
                _ => self.relay.refuse(command, self.device, ctx),
            }
        }
        // Only what shows can be photographed.
        let due = self.shoot_at.filter(|_| self.tab == Tab::Agent);
        let Some(at) = due else { return };
        if now >= at {
            self.shoot_at = None;
            if let Some(page) = self.agent.page() {
                page.shoot(For::Agent);
            }
        } else {
            let wait = std::time::Duration::from_secs_f64(at - now);
            ui.ctx().request_repaint_after(wait);
        }
    }

    /// "Screenshot -> chat": the web view's own picture, or what egui drew.
    fn screenshot(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if !self.doc().is_drawn() {
            let toast = ToastOpts::new(
                "Nothing to capture",
                "Open a local file in the preview first.",
            );
            ctx.toast(toast.action(ToastAction::new("OK")).timeout(2600.0));
            return;
        }
        if let Some(page) = self.doc_mut().page()
            && page.still.is_none()
        {
            page.shoot(For::Chat);
            return;
        }
        let (to, repaint) = (Arc::clone(&self.capture), ui.ctx().clone());
        let (rect, ppp) = (self.page_rect, ui.ctx().pixels_per_point());
        let taken = egui::ScreenshotCallback::new(move |image| {
            let png = view::encode(&image.region(&rect, Some(ppp)));
            *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(png);
            repaint.request_repaint();
        });
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Screenshot(taken));
    }

    fn to_chat(png: Result<Vec<u8>, String>, ctx: &AreaCtx<'_>) {
        let ok = ToastAction::new("OK");
        let toast = match png {
            Ok(png) => {
                ctx.raise(ShellEvent::of(Screenshot(data_url(&png))));
                ToastOpts::new(
                    "Screenshot added to chat",
                    "Captured the preview into the conversation.",
                )
            }
            Err(why) => ToastOpts::new(
                "Capture failed",
                format!("Could not capture the preview: {why}."),
            )
            .tone(ToastTone::Warn),
        };
        ctx.toast(toast.action(ok).timeout(2600.0));
    }

    /// What was picked in the "..." menu.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    fn menu_press(&mut self, press: MenuPress, wheel: bool, zoom: f64, ui: &Ui, ctx: &AreaCtx<'_>) {
        match press {
            MenuPress::Browse => self.browse(ctx),
            MenuPress::Plugins => ctx.open(AreaId::SkillsPlugins),
            MenuPress::Browser => self.open_outside(ctx),
            MenuPress::WheelZoom => self.wheel_mode(self.tab, !wheel),
            MenuPress::Zoom(step) => self.press(step, zoom),
            MenuPress::ToPhone => super::remote::phone::press(ui.ctx()),
            MenuPress::Capture => {
                let now = ui.input(|i| i.time);
                let path = self.doc().path.clone();
                let mut frames = std::mem::take(&mut self.frames);
                frames.start(self.tab, &path, self.page_of(self.tab), now, ctx);
                self.frames = frames;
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

    /// Ctrl/Meta+wheel over the panel, or the plain wheel over the zoom group or with "Wheel zoom" on.
    fn wheel(&mut self, ui: &Ui, group: Rect) {
        let over_page = ui.rect_contains_pointer(self.page_rect) && self.doc().wheel_zoom;
        let always = ui.rect_contains_pointer(group) || over_page;
        let over_panel = ui.rect_contains_pointer(ui.max_rect());
        // Scrolling up is positive here and negative in the DOM the steps were written for.
        let deltas: Vec<f64> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if always || (over_panel && (modifiers.ctrl || modifiers.command)) => {
                        // A line or a page is one mouse notch.
                        let per = match unit {
                            MouseWheelUnit::Point => 1.0,
                            MouseWheelUnit::Line | MouseWheelUnit::Page => 100.0,
                        };
                        Some(f64::from(-delta.y * per))
                    }
                    _ => None,
                })
                .collect()
        });
        self.wheel_by(&deltas);
    }

    /// Zooms by wheel travel in DOM pixels.
    fn wheel_by(&mut self, deltas: &[f64]) {
        let shown = self.zoom();
        let mut zoom = shown;
        for down in deltas {
            match self.wheel.feed(down.clamp(-120.0, 120.0)) {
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
            FileDialogResult::Cancelled | FileDialogResult::PickedMany(_) => {}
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

    /// The tab row: tabs, path, zoom and Pan.
    fn row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let mut field = std::mem::take(&mut self.field);
        self.tight = ui.available_width() <= view::TIGHT;
        let zoom = self.zoom();
        let doc = self.doc();
        let local = doc::classify(&doc.path) == Target::Local;
        let row = Row {
            strip: Strip {
                current: self.tab,
                agent_dot: self.agent_dot,
                ask: self.ask_tab.first(),
            },
            path: &doc.path,
            reveal: local && self.desktop.is_some(),
            ask_image: local && self.tab == Tab::AskLucid,
            mode: doc.mode,
            zoom,
            pan: self.pan,
        };
        let (press, group, pan) = view::row(ui, &row, &mut field, field_id(), ctx.palette());
        self.field = field;
        // Pan and drawing both take the drag, so turning one on puts the other down.
        if pan == Pan::On && self.pan != Pan::On {
            self.markup.tool = Tool::Off;
        }
        self.pan = pan;
        self.wheel(ui, group);
        match press {
            Some(RowPress::Tab(StripPress::Show(tab))) => self.switch(tab),
            Some(RowPress::Tab(StripPress::CloseAsk)) => self.close_ask(),
            Some(RowPress::CopyPath | RowPress::Tab(StripPress::CopyPath)) => {
                ui.ctx().copy_text(self.ask.path.clone());
                let toast = ToastOpts::new("Path copied", self.ask.path.clone());
                ctx.toast(toast.timeout(2600.0));
            }
            Some(RowPress::Reveal) => self.reveal_file(&self.doc().path, ctx),
            Some(RowPress::Tab(StripPress::Reveal)) => {
                self.reveal_file(&self.ask.path, ctx);
            }
            Some(RowPress::Zoom(press)) => self.press(press, zoom),
            Some(RowPress::Open) => {
                let target = unquote(&self.field);
                if !target.is_empty() {
                    // A file you open always lands on your own tab (`openPreviewFile`).
                    self.switch(Tab::Yours);
                    self.field.clone_from(&target);
                    self.load(Tab::Yours, target, ctx);
                    self.sync_field = false;
                }
            }
            None => {}
        }
    }

    /// Shows `path` in the file manager.
    fn reveal_file(&self, path: &str, ctx: &AreaCtx<'_>) {
        let Some(desktop) = &self.desktop else { return };
        if !(desktop.show_in_folder)(&doc::file_path(path)) {
            let toast = ToastOpts::new(
                "Couldn't open the folder",
                "The file must still exist on disk.",
            );
            ctx.toast(toast.tone(ToastTone::Warn).timeout(3000.0));
        }
    }

    /// Opens the shown file in the system's browser (`openPreviewInBrowser`).
    fn open_outside(&self, ctx: &AreaCtx<'_>) {
        let Some(desktop) = &self.desktop else { return };
        let doc = self.doc();
        let toast = if (desktop.open_file)(&doc::file_path(&doc.path)) {
            ToastOpts::new("Opened in your browser", doc.name.clone()).timeout(2600.0)
        } else {
            ToastOpts::new(
                "Could not open it",
                "The file may have moved. Use Show in folder and open it from there.",
            )
            .tone(ToastTone::Warn)
            .timeout(5000.0)
        };
        ctx.toast(toast);
    }

    /// Loads the shown file again.
    fn reload(&mut self, ctx: &AreaCtx<'_>) {
        let target = self.doc().path.clone();
        if !target.is_empty() {
            self.load(self.tab, target, ctx);
        }
    }

    /// What has to happen once a frame before anything of the panel draws, whichever part is first.
    fn begin(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let frame = ui.ctx().cumulative_frame_nr();
        if self.drawn == Some(frame) {
            return;
        }
        let opened = self.drawn.is_none_or(|last| frame.saturating_sub(last) > 1);
        self.drawn = Some(frame);
        if let Some(views) = self.desktop.as_ref().and_then(|d| d.views.as_ref()) {
            views.keep();
        }
        // What an offer asked to show matters only to a panel that was closed.
        let wanted = self.reveal.take();
        if opened {
            self.pill = None;
            // The pages were closed with the panel.
            self.pick.stop(None);
            self.frames.reset();
            self.switch(wanted.unwrap_or_else(|| self.default_tab()));
            if self.tab == Tab::Yours && self.yours.path.is_empty() {
                ui.memory_mut(|m| m.request_focus(field_id()));
            }
        }
        let now = ui.input(|i| i.time);
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C)) {
            self.toggle_pick(now, ctx);
        }
        let mut pick = std::mem::take(&mut self.pick);
        pick.keys(ui, pick.tab().and_then(|t| self.page_of(t)));
        self.pick = pick;
        if self.pan == Pan::On && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.pan = Pan::Left;
        }
        // A press in the web view takes the focus from the window too, so there it stays on.
        let web = matches!(self.doc().shown, Shown::Web(_));
        if !web
            && ui.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::WindowFocused(false)))
            })
        {
            self.pan = Pan::Off;
        }
        // A press that reaches the window is outside the page: the keyboard comes back from it.
        if ui.input(|i| i.pointer.any_pressed()) {
            self.blur_pages();
        }
        self.pages(ui, ctx);
        let own = self.engine_port;
        self.doc_mut().fetch(own, ctx);
        let desktop = self.desktop.clone();
        let muted = *self
            .muted
            .get_or_insert_with(|| ctx.prefs().get(MUTE_KEY).as_deref() == Some("1"));
        for tab in [Tab::Yours, Tab::Agent, Tab::AskLucid] {
            let doc = self.doc_of(tab);
            doc.land(ui, desktop.as_ref(), own, ctx);
            if let Some(page) = doc.page() {
                page.mute(muted);
            }
        }
        self.agent_tools(ui, ctx);
        self.watch_lock(ui, ctx);
        // What was picked from is no page any more.
        if self.pick.tab().is_some_and(|t| self.doc_at(t).ends_pick()) {
            self.stop_pick();
        }
        let mut pick = std::mem::take(&mut self.pick);
        pick.tick(ui, pick.tab().and_then(|t| self.page_of(t)), ctx);
        self.pick = pick;
        let mut frames = std::mem::take(&mut self.frames);
        frames.tick(frames.tab().and_then(|t| self.page_of(t)), ui, ctx);
        self.frames = frames;
        if self.pan == Pan::On {
            self.pan_keys(ui);
        }
    }

    /// The arrow keys move a panned web page; egui's own pages do it in [`pan::surface`].
    fn pan_keys(&mut self, ui: &Ui) {
        if ui.ctx().text_edit_focused() {
            return;
        }
        if let Some(page) = self.doc_mut().page() {
            let by = pan::arrows(ui);
            if by != Vec2::ZERO {
                page.view.scroll(-by.x, -by.y);
            }
        }
    }
}

fn field_id() -> Id {
    Id::unique("lucid-preview-path")
}

/// The Pick button is to take the focus.
#[derive(Clone, Copy)]
struct Refocus;

/// The Pick button (`pickButtonHtml`).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a private helper of the head"
)]
fn pick_button(ui: &mut Ui, on: bool, bare: bool, refocus: Option<Refocus>) -> Response {
    let pick_tip = if cfg!(target_os = "macos") {
        "Pick element · ⌘⇧C|Hover the page and click an element to attach its selector, HTML, \
             styles and a screenshot to the chat. Pick as many as you like; Esc stops."
    } else {
        "Pick element · Ctrl+Shift+C|Hover the page and click an element to attach its selector, \
             HTML, styles and a screenshot to the chat. Pick as many as you like; Esc stops."
    };
    let response = Button {
        bare,
        on,
        ..Button::new(Glyph::Svg(PICK_SVG), "Pick", pick_tip)
    }
    .show(ui);
    if refocus.is_some() {
        response.request_focus();
    }
    response
}

/// The speaker (`#prevMute`); true when it was pressed.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a private helper of the head"
)]
fn mute_button(ui: &mut Ui, muted: bool) -> bool {
    let (glyph, tip) = if muted {
        (
            Glyph::Svg(VOLUME_OFF),
            "Sound is off|Pages in this panel play silently, also while the agent tests them. \
                 Click to turn their sound on.",
        )
    } else {
        (
            Glyph::Icon("volume"),
            "Mute the preview|Silence pages in this panel, also while the agent tests them. \
                 LUCID's own voice is not affected.",
        )
    };
    // No label: the header holds seven buttons beside its title.
    Button {
        bare: true,
        on: muted,
        ..Button::new(glyph, "Mute the preview", tip)
    }
    .show(ui)
    .clicked()
}

fn data_url(png: &[u8]) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    format!("data:image/png;base64,{data}")
}

impl Area for PreviewArea {
    fn id(&self) -> AreaId {
        AreaId::Preview
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.picked(ctx);
        self.curtain(ctx);
        let taken = self
            .capture
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(png) = taken {
            Self::to_chat(png, ctx);
        }
        if let Some((url, _)) = self.link.take_if(|(_, open)| open.take_press()) {
            // `link_request` checked it already; the shell checks once more.
            let _ = ctx.open_external(&url);
        }
    }

    /// Draws nothing. The shell calls it every frame, shown or not, which is where a probe that
    /// waits gets its repaint and a load learns the texture limit.
    fn titlebar_chip_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.max_side = ui.input(|i| i.max_texture_side);
        self.desktop = Desktop::of(ui.ctx());
        self.engine_port = local::engine_port(ui.ctx());
        if let Some(wait) = self.gate.as_ref().and_then(|g| g.due_in(ctx.time())) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        // What the user let the agent open counts for one conversation. Another folder starts a new one.
        if matches!(
            event,
            ShellEvent::SessionOpened { .. } | ShellEvent::WorkspaceOpened(_)
        ) || event.get::<MainMoved>().is_some()
        {
            self.allowed.clear();
            self.hold_back();
        }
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

    /// The panel's buttons (`.kg-tools`) and the shown file's name.
    fn head_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.begin(ui, ctx);
        // `@container (max-width:520px)` of the head: only the glyphs stay. Wider than there, as the
        // labelled buttons with "Browser" (desktop only) need this much room.
        let labelled = if self.desktop.is_some() { 640.0 } else { 560.0 };
        let bare = ui.available_width() < labelled;
        ui.spacing_mut().item_spacing.x = 6.0;
        let armed = self.markup.tool;
        let mut picked = self.device;
        let wheel = self.doc().wheel_zoom;
        let zoom = self.zoom();
        let tight_zoom = self.tight.then_some(zoom);
        let doc = match self.tab {
            Tab::Yours => &self.yours,
            Tab::Agent => &self.agent,
            Tab::AskLucid => &self.ask,
        };
        let local = doc::classify(&doc.path) == Target::Local;
        // The least used go into the menu, so that no button lies on another or on the title.
        let room = ui.available_width();
        let moved = menu::Moved {
            plugins: room < view::ALL_TOOLS,
            browser: (self.desktop.is_some() && room < view::ALL_TOOLS - view::TOOL_STEP)
                .then_some(local),
        };
        let (menu, markup) = (&mut self.menu, &mut self.markup);
        let capturing = self.frames.busy();
        let more = menu::show(ui, menu, markup, wheel, capturing, tight_zoom, moved);
        let icon = |name, label, tip| Button {
            bare,
            ..Button::new(Glyph::Icon(name), label, tip)
        };
        let shot = icon(
            "eye",
            "Screenshot to chat",
            "Send a screenshot to chat|Capture the preview (with your markup) into the conversation.",
        )
        .show(ui)
        .clicked();
        let refocus = self.pick.take_refocus().then_some(Refocus);
        let pick = pick_button(ui, self.pick.on(), bare, refocus);
        self.pick.drew_button(ui, pick.id);
        let pick = pick.clicked();
        let outside = self.desktop.is_some()
            && moved.browser.is_none()
            && ui
                .add_enabled_ui(local, |ui| {
                    icon(
                        "link",
                        "Browser",
                        "Open in your browser|Pop the file shown here out into your default browser, \
                         full size. It runs there as an ordinary local file, outside this sandbox and \
                         with normal network access, so use it for pages you trust.",
                    )
                    .show(ui)
                })
                .inner
                .clicked();
        let muted = self.muted == Some(true);
        let mute = mute_button(ui, muted);
        device::button(ui, &mut picked, menu, bare);
        let reload = icon("refresh", "Reload", "Reload the preview")
            .show(ui)
            .clicked();
        let plugins = !moved.plugins
            && icon(
                "plugins",
                "Plugins",
                "Plugins|Premium LUCID apps and free integrations.",
            )
            .show(ui)
            .clicked();
        view::name(ui, &doc.name, ctx.palette());
        self.device = picked;
        if self.markup.tool != armed && self.markup.tool != Tool::Off {
            self.pan = Pan::Off;
        }
        if let Some(press) = more {
            self.menu_press(press, wheel, zoom, ui, ctx);
        }
        if shot {
            self.screenshot(ui, ctx);
        }
        if pick {
            let now = ui.input(|i| i.time);
            self.toggle_pick(now, ctx);
        }
        if mute {
            let to = if muted {
                MuteState::Sounding
            } else {
                MuteState::Muted
            };
            self.set_muted(to, ctx);
        }
        if outside {
            self.open_outside(ctx);
        }
        if reload {
            self.reload(ctx);
        }
        if plugins {
            ctx.open(AreaId::SkillsPlugins);
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.begin(ui, ctx);
        ui.spacing_mut().item_spacing.y = 0.0;
        // An agent load never eats a path the user is typing.
        if self.sync_field && !ui.memory(|m| m.has_focus(field_id())) {
            self.follow();
        }
        self.sync_field = false;
        self.row(ui, ctx);
        self.pill(ui, ctx);
        let doc = self.doc_mut();
        let path = doc.path.clone();
        if let Some(page) = doc.page()
            && let Some(notice) = &mut page.notice
        {
            notice.poll(&path, ctx);
            if !notice.show(ui, &path, ctx.palette(), ctx) {
                page.notice = None;
            }
        }
        let mut open = None;
        match &self.doc().shown {
            Shown::Ask(server) => {
                if local::question(ui, server, ctx.palette()) {
                    open = Some(server.origin().to_owned());
                }
            }
            Shown::Web(_) | Shown::Loading(..) | Shown::Checking(..)
                if local::server(&path).is_some() =>
            {
                local::network_note(ui, ctx.palette());
            }
            _ => {}
        }
        if let Some(origin) = open {
            self.allowed.insert(origin);
            self.doc_mut().shown = Shown::Waiting(None);
            ui.ctx().request_repaint();
        }
        if self.page_of(self.tab).is_some_and(|page| page.refused) {
            local::refused_note(ui, ctx.palette());
        }
        self.frames.ui(ui, self.tab, ctx.palette());
        self.pick.ui(ui, &path, ctx.palette(), ctx);
        let mut markup = std::mem::take(&mut self.markup);
        self.body(ui, &mut markup, ctx);
        self.markup = markup;
    }
}
