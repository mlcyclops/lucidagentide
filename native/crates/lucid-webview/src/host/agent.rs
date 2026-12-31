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
    /// The address it waits for, until that or a redirect of it is there: an end before that is of another page.
    awaited: RefCell<Option<Awaited>>,
    /// Addresses the page wanted in a new window: they load in this one, at the next turn.
    next: RefCell<Vec<String>>,
    /// A page has loaded and has no glow yet.
    bare: Cell<bool>,
    /// The page moved on by itself: the end of the load it left says nothing.
    left: Cell<bool>,
    closed: Cell<bool>,
}

/// `WebKitGTK` does not say which page has ended, and a page may go elsewhere by itself just when an address is loaded.
struct Awaited {
    url: Url,
    /// Another page came first, so it was asked for again. Then any end counts.
    again: bool,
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

    /// The page wanted something that does not open in this window.
    pub(super) fn not_opened(&self, what: String) {
        self.change(|p| p.stopped = Some(what));
    }

    pub(super) fn moved(&self, url: String) {
        let there = Url::parse(&url).ok();
        if self.awaited.borrow().as_ref().map(|a| &a.url) == there.as_ref() {
            self.awaited.replace(None);
        }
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
        self.change(|p| p.url = url);
        if let Some(n) = self.loading.take() {
            self.answer(n, Ok(Value::Null));
        }
    }

    fn titled(&self, title: String) {
        self.change(|p| p.title = title);
    }

    /// The server sent the window on: what comes is the page that was asked for.
    #[cfg(target_os = "linux")]
    pub(super) fn redirected(&self) {
        self.awaited.replace(None);
    }

    /// The page has loaded.
    pub(super) fn loaded(&self) {
        if self.left.take() {
            return;
        }
        if let Some(awaited) = self.awaited.take().filter(|a| !a.again) {
            self.next.borrow_mut().push(awaited.url.to_string());
            let again = true;
            self.awaited.replace(Some(Awaited { again, ..awaited }));
            return self.say.wake();
        }
        self.bare.set(true);
        self.say.wake();
        if let Some(n) = self.loading.take() {
            self.answer(n, Ok(Value::Null));
        }
    }

    /// The page could not be loaded.
    pub(super) fn failed(&self, why: &str) {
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
        if self.page.borrow().stopped.is_some() {
            self.failed("the page was left");
        } else {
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
        let told = Rc::clone(&self.told);
        let answer: Answer = Box::new(move |result| told.answer(n, result));
        match what {
            Do::Load(url) => match self.told.gate.open(&url) {
                Ok(url) => {
                    self.told.loading.set(Some(n));
                    self.told.change(|p| p.stopped = None);
                    #[cfg(target_os = "linux")]
                    self.told.awaited.replace(
                        Url::parse(&url)
                            .ok()
                            .map(|url| Awaited { url, again: false }),
                    );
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
        .with_navigation_handler(move |to| goes.may_go(&to))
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
            PageLoadEvent::Started => loads.moved(url),
            PageLoadEvent::Finished => loads.loaded(),
        })
}
