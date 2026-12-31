// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's window on every system: what it answers, and what of its page is let through. The window and the web view
//! themselves are the system's part, `Window` in `agent_*.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use url::Url;
use wry::{NewWindowResponse, PageLoadEvent, PermissionResponse, WebViewBuilder};

use super::native::Say;
use super::system::Window;
use crate::agent::{self, AgentWindow, Do, Done, GLOW, Gate, Page, Said};
use crate::views::Event;

/// How an answer reaches the one who asked.
pub(super) type Answer = Box<dyn FnOnce(Result<Value, String>)>;

/// What the system's part tells.
pub(super) struct Told {
    say: Say,
    gate: Gate,
    page: RefCell<Page>,
    /// The [`Do::Load`] that waits for its page.
    loading: Cell<Option<u64>>,
    /// The address it was told to load, until that load has started: an end or a failure before that is of another one.
    awaited: RefCell<Option<Awaited>>,
    /// Addresses the page wanted in a new window: they load in this one, at the next turn.
    next: RefCell<Vec<String>>,
    /// A page has loaded and has no glow yet.
    bare: Cell<bool>,
    /// The page moved on by itself: the end of the load it left says nothing.
    left: Cell<bool>,
    closed: Cell<bool>,
}

/// The page before can end a load, or go elsewhere, after this one was asked for. So what is told is heard from the start
/// of the load that was asked for on, and that one is under way until its page is there. `WebKitGTK` does not say which
/// load has ended or failed, and its address is already the next one's; `WebView2` numbers them.
struct Awaited {
    url: Url,
    stage: Stage,
    /// What the server sent for it is a download, not a page.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "only Linux reads it")
    )]
    download: bool,
    /// It was asked for a second time. Then what takes its place is the answer.
    again: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// The window has the address.
    Told,
    /// The view asked whether it may go there: the next load to start is this one.
    Asked,
    Started,
    /// A navigation of the page before took, or may have taken, its place. At that one's end it is asked for again.
    Replaced,
}

impl Awaited {
    fn new(url: Url) -> Self {
        Self {
            url,
            stage: Stage::Told,
            download: false,
            again: false,
        }
    }
}

impl Told {
    fn answer(&self, n: u64, result: Result<Value, String>) {
        let page = self.page.borrow().clone();
        self.said(Said::Done(Done { n, result, page }));
    }

    /// An answer wakes the app. A change of the page does not: a page can change its title with every key, and each
    /// frame of the app's keeps the page from its next one.
    fn said(&self, said: Said) {
        let wakes = matches!(said, Said::Done(_));
        self.say.tell(Event::Message(said.into_message()));
        if wakes {
            self.say.wake();
        }
    }

    fn change(&self, change: impl FnOnce(&mut Page)) {
        let mut page = self.page.borrow_mut();
        let old = page.clone();
        change(&mut page);
        if *page != old {
            let now = page.clone();
            drop(page);
            self.said(Said::Page(now));
        }
    }

    /// Asks the gate about a navigation of the window or of a frame.
    pub(super) fn may_go(&self, to: &str) -> bool {
        match self.gate.navigate(to) {
            Ok(()) => true,
            Err(why) => {
                self.not_opened(why.words(to));
                false
            }
        }
    }

    /// The view asks before it goes to `to`.
    fn navigates(&self, to: &str) -> bool {
        let go = self.may_go(to);
        let mut awaited = self.awaited.borrow_mut();
        let Some(a) = awaited.as_mut() else {
            return go;
        };
        let ours = Url::parse(to).is_ok_and(|to| to == a.url);
        match a.stage {
            Stage::Told if ours => {
                a.stage = Stage::Asked;
                // Refused: it never starts, and its failure is the answer.
                if !go {
                    *awaited = None;
                }
            }
            // The page before asked to go elsewhere first: the load that starts now may be that one. A frame of it asks
            // the same way, and then the address is loaded once more than needed.
            Stage::Asked if go && !ours && !a.again => a.stage = Stage::Replaced,
            _ => (),
        }
        go
    }

    /// Whether what is told now is of a load before the one that was asked for.
    fn earlier(&self) -> bool {
        matches!(
            self.awaited.borrow().as_ref(),
            Some(Awaited {
                stage: Stage::Told | Stage::Asked,
                ..
            })
        )
    }

    /// Whether a load was asked for whose page is not there yet.
    #[cfg(windows)]
    pub(super) fn awaits(&self) -> bool {
        self.awaited.borrow().is_some()
    }

    /// The page wanted something that does not open in this window.
    pub(super) fn not_opened(&self, what: String) {
        self.change(|p| p.stopped = Some(what));
    }

    /// The page of the load that was asked for is there.
    pub(super) fn came(&self) {
        self.awaited
            .borrow_mut()
            .take_if(|a| a.stage == Stage::Started);
    }

    /// The page has another address and has not loaded anything: a place on it, or one it gave itself.
    fn at(&self, url: String) {
        self.change(|p| {
            // An empty window has none.
            if !p.url.is_empty() {
                p.url = url;
            }
        });
    }

    /// Another page is there.
    pub(super) fn moved(&self, url: String) {
        self.change(|p| {
            if p.url != url {
                *p = Page {
                    url,
                    ..Page::default()
                };
            }
        });
    }

    /// Whether `url`, which the window was just given, is a place on the page it has: no system loads anything then, and
    /// none tells of an end.
    fn within_page(&self, url: String) {
        let page_of = |url: &str| {
            let mut url = Url::parse(url).ok()?;
            let place = url.fragment().is_some();
            url.set_fragment(None);
            Some((url, place))
        };
        let shown = self.page.borrow().url.clone();
        let here = matches!((page_of(&shown), page_of(&url)), (Some((now, _)), Some((to, true))) if now == to);
        // `WebKitGTK` loads the page again when it is given the very address it shows.
        if !here || (cfg!(target_os = "linux") && shown == url) {
            return;
        }
        self.awaited.replace(None);
        self.at(url);
        if let Some(n) = self.loading.take() {
            self.answer(n, Ok(Value::Null));
        }
    }

    fn titled(&self, title: String) {
        self.change(|p| p.title = title);
    }

    /// A load has started. True when it is the one that was asked for.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn started(&self) -> bool {
        let mut awaited = self.awaited.borrow_mut();
        let ours = awaited.as_mut().filter(|a| a.stage == Stage::Asked);
        ours.map(|a| a.stage = Stage::Started).is_some()
    }

    /// The server's answer to the load that has started is no page.
    #[cfg(target_os = "linux")]
    pub(super) fn downloads(&self) {
        if let Some(a) = self.awaited.borrow_mut().as_mut()
            && a.stage == Stage::Started
        {
            a.download = true;
        }
    }

    /// Whether an interruption now is a navigation of the page before, taking the place of the load that was asked for:
    /// that one has started and what the server sent did not end it. Only once, so that there is an answer.
    #[cfg(target_os = "linux")]
    pub(super) fn may_be_replaced(&self) -> bool {
        matches!(
            self.awaited.borrow().as_ref(),
            Some(Awaited {
                stage: Stage::Started,
                download: false,
                again: false,
                ..
            })
        )
    }

    /// The page's process is gone, and with it every load.
    #[cfg(target_os = "linux")]
    pub(super) fn crashed(&self) {
        self.awaited.replace(None);
        self.failed("the page crashed");
    }

    /// The page has loaded.
    pub(super) fn loaded(&self) {
        if self.left.take() {
            return;
        }
        self.bare.set(true);
        self.say.wake();
        if self.earlier() {
            return;
        }
        let replaced = self.awaited.borrow_mut().take();
        if let Some(a) = replaced.filter(|a| a.stage == Stage::Replaced) {
            self.next.borrow_mut().push(a.url.to_string());
            self.awaited.replace(Some(Awaited {
                again: true,
                ..Awaited::new(a.url)
            }));
            return;
        }
        if let Some(n) = self.loading.take() {
            self.answer(n, Ok(Value::Null));
        }
    }

    /// The page could not be loaded.
    pub(super) fn failed(&self, why: &str) {
        if self.earlier() {
            return;
        }
        self.awaited.replace(None);
        if let Some(n) = self.loading.take() {
            let stopped = self.page.borrow().stopped.clone();
            self.answer(
                n,
                Err(stopped.map_or_else(
                    || why.to_owned(),
                    |to| format!("LUCID stopped a redirect to {to}"),
                )),
            );
        }
    }

    /// The page went to another address before it had loaded. Its own redirect goes on; a stopped one is a failure.
    #[cfg_attr(
        target_os = "macos",
        expect(dead_code, reason = "wry reports no load failure on macOS")
    )]
    pub(super) fn went_on(&self) {
        if self.earlier() {
            return;
        }
        if self.page.borrow().stopped.is_some() {
            self.failed("the page was left");
        } else {
            // Left before its page was there: the page before went elsewhere just then.
            if let Some(a) = self.awaited.borrow_mut().as_mut()
                && !a.again
            {
                a.stage = Stage::Replaced;
            }
            self.left.set(true);
        }
    }

    /// The user closed the window, or the page closed itself.
    pub(super) fn closed(&self) {
        self.closed.set(true);
        self.say.wake();
    }
}

/// The agent's window.
pub(super) struct Agent {
    window: Window,
    told: Rc<Told>,
    /// Whether the engine is out of the page's reach, so pages may load. Until then the first address waits.
    guarded: Rc<Cell<Option<Result<(), String>>>>,
    first: Option<(u64, String)>,
}

impl Agent {
    pub(super) fn open(a: &AgentWindow, say: Say) -> Result<Self, String> {
        let told = Rc::new(Told {
            say,
            gate: Gate::new(a.engine_port),
            page: RefCell::default(),
            loading: Cell::default(),
            awaited: RefCell::default(),
            next: RefCell::default(),
            bare: Cell::default(),
            left: Cell::default(),
            closed: Cell::default(),
        });
        // Such an address leaves its port out, so no rule could name it.
        if matches!(a.engine_port, 80 | 443) {
            return Err(format!(
                "LUCID's engine is on port {}, which web pages use",
                a.engine_port
            ));
        }
        make_store(&a.store)?;
        #[cfg(target_os = "linux")]
        gtk::init().map_err(|e| format!("GTK could not start: {e}"))?;
        // On Linux the window makes its context itself: wry's has no sandbox.
        #[cfg(target_os = "linux")]
        let builder = WebViewBuilder::new();
        #[cfg(not(target_os = "linux"))]
        let mut store = wry::WebContext::new(Some(a.store.clone()));
        #[cfg(not(target_os = "linux"))]
        let builder = WebViewBuilder::new_with_web_context(&mut store);
        let builder = super::no_menu::builder(builder);
        let window = Window::open(a, rules(builder, &told), &told)?;
        let guarded = Rc::new(Cell::new(None));
        let (tell, wake) = (Rc::clone(&guarded), Rc::clone(&told));
        window.keep_from(
            a,
            Box::new(move |r| {
                tell.set(Some(r.map(drop)));
                wake.say.wake();
            }),
        );
        Ok(Self {
            window,
            told,
            guarded,
            first: None,
        })
    }

    /// What there is to do between two questions. False once the window is closed.
    pub(super) fn turn(&mut self) -> bool {
        if self.told.closed.get() {
            return false;
        }
        if let Some(url) = self.window.address() {
            self.told.at(url);
        }
        self.window.turn(&self.told);
        if let Some(guarded) = self.guarded.take() {
            if let Some((n, url)) = self.first.take() {
                match &guarded {
                    Ok(()) => {
                        self.window.load(&url);
                        self.told.within_page(url);
                    }
                    // Without its guard the window loads nothing.
                    Err(why) => {
                        self.told.loading.set(None);
                        self.told
                            .answer(n, Err(format!("the engine could not be kept apart: {why}")));
                    }
                }
            }
            self.guarded.set(Some(guarded));
        }
        for url in self.told.next.take() {
            if self.told.may_go(&url) {
                self.window.load(&url);
            }
        }
        if self.told.bare.take() {
            self.window.script(GLOW, Box::new(|_| ()));
        }
        let url = self.told.page.borrow().url.clone();
        self.window.set_title(&agent::window_title(&url));
        true
    }

    pub(super) fn ask(&mut self, n: u64, what: Do) {
        // The view may be gone already, and the next turn says so.
        if self.told.closed.get() {
            return;
        }
        let told = Rc::clone(&self.told);
        let answer: Answer = Box::new(move |result| told.answer(n, result));
        match what {
            Do::Load(url) => match self.told.gate.open(&url) {
                Ok(url) => {
                    self.told.loading.set(Some(n));
                    self.told.change(|p| p.stopped = None);
                    #[cfg(not(target_os = "macos"))]
                    match Url::parse(&url) {
                        Ok(url) => drop(self.told.awaited.replace(Some(Awaited::new(url)))),
                        Err(_) => drop(self.told.awaited.take()),
                    }
                    self.told.left.set(false);
                    self.first = Some((n, url));
                }
                Err(why) => answer(Err(why.to_string())),
            },
            Do::Mouse(mouse, x, y) => self.window.mouse(mouse, x, y, answer),
            Do::Key(key, held) => self.window.key(&key, &held, answer),
            Do::Text(text) => self.window.text(&text, answer),
            Do::Fill(text) => self.window.fill(&text, answer),
            Do::Script(js) => self.window.script(&js, answer),
            Do::Shot(widest) => self.window.shot(widest, answer),
            Do::Size => {
                let (w, h) = self.window.size();
                answer(Ok(json!([w, h])));
            }
        }
    }
}

/// The folder of the window's cookies, for the user alone.
fn make_store(folder: &std::path::Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    let made = builder.create(folder);
    // One that was there already may be open to others.
    #[cfg(unix)]
    let made = made.and_then(|()| {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
    });
    made.map_err(|e| {
        format!(
            "the browser's folder {} cannot be made: {e}",
            folder.display()
        )
    })
}

/// What the page may do, the same on every system. No script bridge, no download, no permission, no second window.
fn rules<'a>(builder: WebViewBuilder<'a>, told: &Rc<Told>) -> WebViewBuilder<'a> {
    let [goes, opens, titled, loads] = std::array::from_fn(|_| Rc::clone(told));
    builder
        .with_devtools(false)
        .with_focused(true)
        .with_hotkeys_zoom(false)
        .with_back_forward_navigation_gestures(false)
        .with_navigation_handler(move |to| goes.navigates(&to))
        .with_new_window_req_handler(move |url, _| {
            // As `setWindowOpenHandler` in `desktop/main.ts`: an empty window or a document of the page's own does not
            // take the place of the page.
            if url.starts_with("http://") || url.starts_with("https://") {
                opens.next.borrow_mut().push(url);
                opens.say.wake();
            }
            NewWindowResponse::Deny
        })
        .with_download_started_handler(|_, _| false)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_document_title_changed_handler(move |title| titled.titled(title))
        .with_on_page_load_handler(move |event, url| match event {
            PageLoadEvent::Started => {
                loads.came();
                loads.moved(url);
            }
            PageLoadEvent::Finished => loads.loaded(),
        })
}
