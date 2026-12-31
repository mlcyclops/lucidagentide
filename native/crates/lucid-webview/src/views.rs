// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The queue between a panel that shows web content and the host that owns the native views.
//!
//! A panel holds one [`View`] per page and never sees the toolkit: it says what to load and how to
//! lay it out, and reads what the page sent. Nothing starts before the first [`Views::open`], and
//! dropping a [`View`] closes its page. Tests play the host with [`Views::take_commands`] and
//! [`Views::push`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value, json};

use crate::agent::is_answer;
use crate::agent::{AgentWindow, Do};
use crate::message::LucidMessage;
use crate::window::OldWindow;

/// Unread events kept per view. A page can send without end, so older ones make room.
const EVENTS_MAX: usize = 256;

/// Names one view for as long as the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ViewId(u64);

/// For [`crate::wire`]: the same view on both sides of the library.
#[cfg(any(test, target_os = "linux"))]
impl ViewId {
    pub(crate) const fn from_number(n: u64) -> Self {
        Self(n)
    }

    pub(crate) const fn number(self) -> u64 {
        self.0
    }
}

/// What a view shows.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Source {
    /// A document the app holds, served to the view from memory.
    Document {
        /// Its MIME type.
        mime: &'static str,
        /// Its bytes.
        body: Vec<u8>,
        /// The `sandbox` attribute of its frame; `None` for a PDF, which the engine's own viewer
        /// shows and a sandbox would block.
        sandbox: Option<&'static str>,
    },
    /// A web address. The caller has checked that it may load.
    Remote {
        /// The address.
        url: String,
        /// The `sandbox` attribute of its frame.
        sandbox: &'static str,
    },
    /// The whole old window. It has the engine's token, so it is no page's frame: see [`crate::window`].
    Window(Box<OldWindow>),
    /// The agent's browser, a window of its own: see [`crate::agent`]. It takes only [`View::ask`].
    Agent(AgentWindow),
}

/// Without the document or the address: either can carry a credential.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document { mime, body, .. } => f
                .debug_struct("Document")
                .field("mime", mime)
                .field("len", &body.len())
                .finish_non_exhaustive(),
            Self::Remote { .. } => f.debug_struct("Remote").finish_non_exhaustive(),
            Self::Window(w) => w.fmt(f),
            Self::Agent(a) => a.fmt(f),
        }
    }
}

/// How the page's frame lies in the view, in UI points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// The frame's width before the zoom.
    pub width: f64,
    /// The frame's height before the zoom.
    pub height: f64,
    /// The zoom.
    pub zoom: f64,
    /// Drawn as a device: rounded, with room around it.
    pub device: bool,
    /// The ground around the frame, `[r, g, b]`.
    pub ground: [u8; 3],
}

/// What a panel asks of the host.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Command {
    /// Show this, starting the view if there is none yet.
    Load(ViewId, Source),
    /// Hand this to the frame around the page.
    Call(ViewId, Value),
    /// Ask the agent's window for this, under this number.
    Ask(ViewId, u64, Do),
    /// Photograph what the view shows; answered with [`Event::Shot`].
    Shot(ViewId),
    /// The user pressed outside the page: the keyboard is the window's again.
    Blur(ViewId),
    /// The page is done with.
    Close(ViewId),
}

/// What a view has to say.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The page's `load` event.
    Loaded,
    /// The page, or the frame around it, sent this. Pages are untrusted.
    Message(LucidMessage),
    /// The view could not be started, and why.
    Failed(String),
    /// The photograph, as PNG bytes, or why there is none.
    Shot(Result<Vec<u8>, String>),
    /// The host closed the view because its panel is no longer shown.
    Closed,
}

#[derive(Debug, Default)]
struct Inner {
    last: u64,
    commands: Vec<Command>,
    /// One entry per open view.
    events: BTreeMap<ViewId, Vec<Event>>,
    shown: bool,
}

/// The queue. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Views(Arc<Mutex<Inner>>);

impl Views {
    /// Opens a view on `source`.
    #[must_use]
    pub fn open(&self, source: Source) -> View {
        let mut q = self.lock();
        q.last += 1;
        let id = ViewId(q.last);
        q.events.insert(id, Vec::new());
        q.commands.push(Command::Load(id, source));
        drop(q);
        View {
            views: self.clone(),
            id,
            layout: None,
        }
    }

    /// Says that the panel is drawn this frame. The host closes every view after a frame without.
    pub fn keep(&self) {
        self.lock().shown = true;
    }

    /// Host: whether [`Views::keep`] was called since the last time this was asked.
    pub fn take_shown(&self) -> bool {
        std::mem::take(&mut self.lock().shown)
    }

    /// Host: takes what the panels asked for, oldest first.
    pub fn take_commands(&self) -> Vec<Command> {
        std::mem::take(&mut self.lock().commands)
    }

    /// Host: hands `event` to the panel. One for a closed view is dropped.
    pub fn push(&self, view: ViewId, event: Event) {
        if let Some(events) = self.lock().events.get_mut(&view) {
            if events.len() >= EVENTS_MAX {
                // A page that floods does not push out what the host has to say, nor an
                // answer of the agent's window. A page that sends answers' names gains only
                // that its own messages go after its others.
                let message = |e: &Event| matches!(e, Event::Message(_));
                let oldest = events
                    .iter()
                    .position(|e| matches!(e, Event::Message(m) if !is_answer(m)))
                    .or_else(|| events.iter().position(message));
                events.remove(oldest.unwrap_or(0));
            }
            events.push(event);
        }
    }

    /// In the web view library: queues what the app's own queue said.
    #[cfg(any(test, all(target_os = "linux", web_host)))]
    pub(crate) fn forward(&self, command: Command) {
        let mut q = self.lock();
        match &command {
            // As `open` and `load` do: what the old page still had to say is dropped.
            Command::Load(id, _) => drop(q.events.insert(*id, Vec::new())),
            Command::Close(id) => drop(q.events.remove(id)),
            _ => {}
        }
        q.commands.push(command);
    }

    /// In the web view library: takes what all views had to say.
    #[cfg(any(test, all(target_os = "linux", web_host)))]
    pub(crate) fn take_events(&self) -> Vec<(ViewId, Event)> {
        let mut q = self.lock();
        let of = |(id, events): (&ViewId, &mut Vec<Event>)| {
            let id = *id;
            std::mem::take(events).into_iter().map(move |e| (id, e))
        };
        q.events.iter_mut().flat_map(of).collect()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One open view. Dropping it closes the page.
#[derive(Debug)]
pub struct View {
    views: Views,
    id: ViewId,
    layout: Option<Layout>,
}

impl View {
    /// Its name, for the place the panel reserves.
    pub fn id(&self) -> ViewId {
        self.id
    }

    /// Shows `source` instead. What the old page still had to say is dropped.
    pub fn load(&mut self, source: Source) {
        // The host may have closed the view meanwhile and makes a new one, which has no layout.
        self.layout = None;
        let mut q = self.views.lock();
        if let Some(events) = q.events.get_mut(&self.id) {
            events.clear();
        }
        q.commands.push(Command::Load(self.id, source));
    }

    /// Lays the page out; nothing is sent when it already lies so.
    pub fn lay_out(&mut self, layout: Layout) {
        if self.layout == Some(layout) {
            return;
        }
        self.layout = Some(layout);
        let [r, g, b] = layout.ground;
        self.call(json!({ "layout": {
            "w": layout.width,
            "h": layout.height,
            "zoom": layout.zoom,
            "device": layout.device,
            "ground": format!("rgb({r} {g} {b})"),
        }}));
    }

    /// Lets a drag move the page instead of reaching it.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub fn pan(&self, on: bool) {
        self.call(json!({ "pan": on }));
    }

    /// Silences what the page plays (`preview_mute.ts`).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub fn mute(&self, on: bool) {
        self.call(json!({ "mute": on }));
    }

    /// Draws the outline of the element the user is picking, or takes it away.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub fn pick(&self, on: bool) {
        self.call(json!({ "pick": on }));
    }

    /// Moves the page by this many points.
    pub fn scroll(&self, x: f32, y: f32) {
        self.call(json!({ "scroll": [x, y] }));
    }

    /// Sends the page `{__lucid: kind, ...fields}` as a `message` event from its parent.
    pub fn post(&self, kind: &str, mut fields: Map<String, Value>) {
        fields.insert("__lucid".to_owned(), kind.into());
        self.call(json!({ "post": fields }));
    }

    /// Says `fields` to the old window (`lucidWindow` in `window.js`).
    pub fn tell(&self, fields: Map<String, Value>) {
        self.call(Value::Object(fields));
    }

    /// Asks the agent's window for `what`. [`crate::agent::Said::Done`] answers with the same `n`.
    pub fn ask(&self, n: u64, what: Do) {
        self.views
            .lock()
            .commands
            .push(Command::Ask(self.id, n, what));
    }

    /// Gives the keyboard back to the window, for a press outside the page.
    pub fn blur(&self) {
        self.views.lock().commands.push(Command::Blur(self.id));
    }

    /// Asks for a photograph of what the view shows.
    pub fn shot(&self) {
        self.views.lock().commands.push(Command::Shot(self.id));
    }

    /// Takes what the view had to say, oldest first.
    pub fn events(&self) -> Vec<Event> {
        self.views
            .lock()
            .events
            .get_mut(&self.id)
            .map(std::mem::take)
            .unwrap_or_default()
    }

    fn call(&self, call: Value) {
        self.views
            .lock()
            .commands
            .push(Command::Call(self.id, call));
    }
}

impl Drop for View {
    fn drop(&mut self) {
        let mut q = self.views.lock();
        q.events.remove(&self.id);
        q.commands.push(Command::Close(self.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Source {
        Source::Document {
            mime: "text/html",
            body: b"<p>secret</p>".to_vec(),
            sandbox: Some("allow-scripts"),
        }
    }

    #[test]
    fn nothing_starts_before_a_page_and_dropping_it_closes_it() {
        let views = Views::default();
        assert_eq!(views.take_commands(), []);
        let view = views.open(page());
        let id = view.id();
        assert_eq!(views.take_commands(), [Command::Load(id, page())]);
        drop(view);
        assert_eq!(views.take_commands(), [Command::Close(id)]);
        views.push(id, Event::Loaded);
        assert!(views.lock().events.is_empty());
    }

    #[test]
    fn a_layout_is_sent_once_until_it_changes() {
        let views = Views::default();
        let mut view = views.open(page());
        views.take_commands();
        let mut layout = Layout {
            width: 800.0,
            height: 600.0,
            zoom: 1.0,
            device: false,
            ground: [1, 2, 3],
        };
        view.lay_out(layout);
        view.lay_out(layout);
        assert_eq!(views.take_commands().len(), 1);
        layout.zoom = 1.1;
        view.lay_out(layout);
        assert_eq!(views.take_commands().len(), 1);
    }

    #[test]
    fn a_page_loaded_into_a_view_gets_its_layout_again() {
        let views = Views::default();
        let mut view = views.open(page());
        let layout = Layout {
            width: 100.0,
            height: 50.0,
            zoom: 1.0,
            device: false,
            ground: [0, 0, 0],
        };
        view.lay_out(layout);
        views.take_commands();
        // The host closes a view whose panel was put away; the next page is in a new one.
        view.load(page());
        view.lay_out(layout);
        assert!(matches!(
            views.take_commands().as_slice(),
            [Command::Load(..), Command::Call(..)]
        ));
    }

    #[test]
    fn a_page_that_sends_without_end_keeps_only_the_newest() {
        let views = Views::default();
        let view = views.open(page());
        for n in 0..EVENTS_MAX + 5 {
            views.push(view.id(), Event::Failed(n.to_string()));
        }
        let events = view.events();
        assert_eq!(events.len(), EVENTS_MAX);
        assert_eq!(events[0], Event::Failed("5".into()));
        assert_eq!(view.events(), []);
    }

    #[test]
    fn a_flood_of_messages_keeps_the_hosts_events() {
        let views = Views::default();
        let view = views.open(page());
        views.push(view.id(), Event::Shot(Ok(vec![1])));
        let message = crate::message::parse(r#"{"__lucid":"k"}"#).expect("message");
        for _ in 0..EVENTS_MAX + 5 {
            views.push(view.id(), Event::Message(message.clone()));
        }
        assert_eq!(view.events()[0], Event::Shot(Ok(vec![1])));
    }

    #[test]
    fn a_page_that_keeps_changing_never_pushes_out_an_answer() {
        let views = Views::default();
        let view = views.open(page());
        let message = |kind: &str| {
            let body = format!(r#"{{"__lucid":"{kind}"}}"#);
            Event::Message(crate::message::parse(&body).expect("message"))
        };
        views.push(view.id(), message("agent-done"));
        for _ in 0..EVENTS_MAX + 5 {
            views.push(view.id(), message("agent-page"));
        }
        assert_eq!(view.events()[0], message("agent-done"));
    }

    #[test]
    fn a_new_page_does_not_hear_the_old_one() {
        let views = Views::default();
        let mut view = views.open(page());
        views.push(view.id(), Event::Loaded);
        view.load(page());
        assert_eq!(view.events(), []);
    }

    #[test]
    fn a_forwarded_view_has_events_until_it_is_closed() {
        let views = Views::default();
        let id = ViewId(9);
        views.push(id, Event::Loaded);
        assert_eq!(views.take_events(), []);
        views.forward(Command::Load(id, page()));
        views.push(id, Event::Loaded);
        views.forward(Command::Load(id, page()));
        assert_eq!(views.take_events(), [], "the old page's");
        views.push(id, Event::Loaded);
        assert_eq!(views.take_events(), [(id, Event::Loaded)]);
        views.forward(Command::Close(id));
        views.push(id, Event::Loaded);
        assert_eq!(views.take_events(), []);
        assert_eq!(views.take_commands().len(), 3);
    }

    #[test]
    fn debug_shows_neither_the_document_nor_the_address() {
        let remote = Source::Remote {
            url: "https://example.com/?token=T-MARKER".into(),
            sandbox: "",
        };
        let text = format!("{:?} {remote:?}", page());
        assert!(
            !text.contains("secret") && !text.contains("T-MARKER"),
            "{text}"
        );
    }
}
