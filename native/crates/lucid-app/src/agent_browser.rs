// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's browser: what `desktop/main.ts` does between the engine's mailbox (`/api/browser/commands`) and the
//! window (P-BROWSER.1, P-BROWSER.2, P-JEV.4). The agent's `browser_*` tools wait at the engine for what is posted here.
//!
//! One thread runs the commands in their order. The window is `lucid_webview::agent`, on the window thread.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;
use lucid_features::browser_snapshot::{
    BrowserAction, BrowserActionKind, SNAPSHOT_JS, freshness_js, is_browser_page_shape, settle_js,
    target_js,
};
use lucid_relay_client::browser_keys::{KeyModifier, parse_key_combo};
use lucid_ui::areas::chat::agent_browser::{AgentBrowser, StoppedAt, set_agent_browser};
use lucid_ui::areas::{Engine as _, EngineCall};
use lucid_ui::engine::ApiEngine;
use lucid_webview::agent::{AgentWindow, Do, FLASH, Modifier, Mouse, Page, Said, Shot, Stopped};
use lucid_webview::views::{Event, Source, View, Views};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

/// `startAgentBrowserLoop`.
const TICK: Duration = Duration::from_millis(500);
/// How often the answer of the window is looked for. A thread of its own waits here, and only during a command.
const LOOK: Duration = Duration::from_millis(8);
/// The window thread is woken again after so many looks, should it have missed the first time.
const WAKE_EVERY: u32 = 32;
/// The widest picture the agent gets.
const WIDEST: u32 = 1100;
/// The moves of a drag (`agentBrowserDrag`).
const STEPS: u32 = 10;
/// The moves on the spot at its end, and the wait after each. A target has to have answered the last move before the
/// button comes up, or the desktop's drag and drop takes the drag as given up.
const HOLD: (u32, Duration) = (3, Duration::from_millis(50));
/// The user closed the window: the words of the old app and of the engine.
const CLOSED: &str = "browser closed by user";
/// How long the engine waits for an answer (`waitBrowserResult` in `desktop/dev.ts`). Nobody hears a later one, and the
/// commands behind it would wait.
const OPEN_LIMIT: Duration = Duration::from_secs(20);
const LIMIT: Duration = Duration::from_secs(10);
/// How long one look at the page may take.
const LOOK_LIMIT: Duration = Duration::from_millis(800);
const NO_ANSWER: &str = "the browser window did not answer in time";

/// How long the page has to take in what was typed or pressed, and for each key more. It ends early when the page has.
const SEEN: Duration = Duration::from_millis(500);
const SEEN_KEY: Duration = Duration::from_millis(100);
/// The engine waits 15 s for the end of a long text.
const SEEN_MOST: Duration = Duration::from_secs(13);

/// Counts the trusted `event`s that reach the page from now on. Input arrives a moment after it was given, and what comes
/// next (a fill, a picture, the end of a step) must find it done.
fn arm(event: &str) -> String {
    format!(
        r#"void ((s) => {{ s.n = 0; if (s["{event}"]) return; s["{event}"] = true;
  addEventListener("{event}", (e) => {{ if (e.isTrusted) s.n++; }}, true); }})(globalThis.__lucidSeen ??= {{}})"#
    )
}

/// Ends when [`arm`] has counted `times`, or after `limit`, with the count: a click into a frame of another site is not seen here.
fn seen(times: u64, limit: Duration) -> String {
    format!(
        "new Promise((r) => {{ const end = performance.now() + {}; const look = () => {{ const s = globalThis.__lucidSeen; \
         if (!s || s.n >= {times} || performance.now() > end) r(s?.n ?? null); else setTimeout(look, 4); }}; look(); }})",
        limit.as_millis()
    )
}

/// What the commands need of the window. The tests have one without a web view.
trait Window {
    /// Asks and waits for the answer.
    fn ask(&mut self, what: Do, limit: Duration) -> Result<Value, String>;
    /// The page as it is now.
    fn page(&self) -> Page;
    fn sleep(&self, how_long: Duration);
}

/// What a command brings back, besides the title and the address.
type Extra = Map<String, Value>;

/// A command that failed. `stale`: nothing was done, because the page is no longer the one it was meant for.
#[derive(Debug, PartialEq, Eq)]
struct Failed {
    why: String,
    stale: bool,
}

impl From<String> for Failed {
    fn from(why: String) -> Self {
        Self { why, stale: false }
    }
}

fn stale(why: &str) -> Failed {
    Failed {
        why: why.to_owned(),
        stale: true,
    }
}

/// `could not do x: why`, but an end by the user is told as it is.
fn named(what: &str) -> impl Fn(String) -> String + '_ {
    move |why| {
        if why == CLOSED {
            why
        } else {
            format!("{what} failed: {why}")
        }
    }
}

/// The commands on an open window.
struct Hands<'a, W> {
    window: &'a mut W,
    /// The width of the newest picture the agent has. It aims in that picture's pixels.
    shot_width: &'a mut Option<u32>,
}

impl<W: Window> Hands<'_, W> {
    fn ask(&mut self, what: Do) -> Result<Value, String> {
        self.window.ask(what, LIMIT)
    }

    /// Gives input and waits until the page has it: as many of `event` as `give` says.
    fn input(
        &mut self,
        event: &str,
        give: impl FnOnce(&mut Self) -> Result<u64, String>,
    ) -> Result<(), String> {
        // A page that is on its way elsewhere answers neither; the input itself still counts.
        let _ = self.window.ask(Do::Script(arm(event)), SEEN);
        let times = give(self)?;
        let limit = (SEEN + SEEN_KEY * u32::try_from(times).unwrap_or(0)).min(SEEN_MOST);
        match self
            .window
            .ask(Do::Script(seen(times, limit)), limit + SEEN)
        {
            Err(why) if why == CLOSED => Err(why),
            // None at all is a field in a frame of another site, or a page that went on: nobody can tell.
            Ok(n) if n.as_u64().is_some_and(|n| n > 0 && n < times) => {
                Err(format!("the page took only {n} of {times} keys in time"))
            }
            _ => Ok(()),
        }
    }

    fn size(&mut self) -> Result<(f64, f64), String> {
        let v = self.ask(Do::Size)?;
        match (v[0].as_f64(), v[1].as_f64()) {
            (Some(w), Some(h)) => Ok((w, h)),
            _ => Err("the window has no size".to_owned()),
        }
    }

    /// `agentMapPoint`: a point of the picture as a point of the page. Without a picture it is one already.
    fn point(&mut self, x: f64, y: f64) -> Result<(f64, f64), String> {
        let (w, h) = self.size()?;
        let ratio = self
            .shot_width
            .filter(|s| *s > 0)
            .map_or(1.0, |s| w / f64::from(s));
        let inside = |v: f64, end: f64| (v * ratio).round().clamp(0.0, (end - 1.0).max(0.0));
        Ok((inside(x, w), inside(y, h)))
    }

    /// Moves there first: a menu that opens under the mouse has to see it come.
    fn click_at(&mut self, (x, y): (f64, f64), button: Button) -> Result<(), String> {
        let (down, up) = match button {
            Button::Left => (Mouse::LeftDown, Mouse::LeftUp),
            Button::Right => (Mouse::RightDown, Mouse::RightUp),
        };
        self.input("mouseup", |hands| {
            for what in [Mouse::Move, down, up] {
                hands.ask(Do::Mouse(what, x, y))?;
            }
            Ok(1)
        })
    }

    fn click(&mut self, x: f64, y: f64, button: Button) -> Result<(), String> {
        let at = self.point(x, y)?;
        self.click_at(at, button)
    }

    /// Lists, sliders and canvases read the moves between the press and the release.
    fn drag(&mut self, from: (f64, f64), to: (f64, f64)) -> Result<(), String> {
        let (x, y) = self.point(from.0, from.1)?;
        let (to_x, to_y) = self.point(to.0, to.1)?;
        self.input("mouseup", |hands| {
            hands.ask(Do::Mouse(Mouse::Move, x, y))?;
            hands.ask(Do::Mouse(Mouse::LeftDown, x, y))?;
            for i in 1..=STEPS {
                let part = f64::from(i) / f64::from(STEPS);
                let at = |a: f64, b: f64| (a + (b - a) * part).round();
                hands.ask(Do::Mouse(Mouse::Drag, at(x, to_x), at(y, to_y)))?;
                // About a frame, so the page's listeners run.
                hands.window.sleep(Duration::from_millis(16));
            }
            for _ in 0..HOLD.0 {
                hands.ask(Do::Mouse(Mouse::Drag, to_x, to_y))?;
                hands.window.sleep(HOLD.1);
            }
            hands.ask(Do::Mouse(Mouse::LeftUp, to_x, to_y)).map(|_| 1)
        })
    }

    /// `agentBrowserKeys`. The combo is read here again: what reaches the page is decided at the window.
    fn keys(&mut self, keys: &str) -> Result<(), String> {
        let combo = parse_key_combo(keys)?;
        let held = combo.modifiers.iter().map(|m| match m {
            KeyModifier::Control => Modifier::Control,
            KeyModifier::Alt => Modifier::Alt,
            KeyModifier::Shift => Modifier::Shift,
            KeyModifier::Meta => Modifier::Meta,
        });
        let press = Do::Key(combo.key_code, held.collect());
        self.input("keyup", |hands| hands.ask(press).map(|_| 1))
            .map_err(named("key press"))
    }

    fn capture(&mut self) -> Result<Extra, String> {
        let v = self.ask(Do::Shot(WIDEST))?;
        let shot: Shot = serde_json::from_value(v).map_err(|e| e.to_string())?;
        *self.shot_width = Some(shot.width);
        // Behind the picture, so the flash is not in it. Not waited for: a page that is on its way elsewhere never
        // answers a script.
        let _ = self
            .window
            .ask(Do::Script(FLASH.to_owned()), Duration::ZERO);
        let png = format!("data:image/png;base64,{}", shot.png);
        Ok(Map::from_iter([("png".to_owned(), png.into())]))
    }

    fn scroll(&mut self, dy: f64) -> Result<(), String> {
        let step = dy.round().clamp(-20_000.0, 20_000.0);
        self.ask(Do::Script(format!("void window.scrollBy(0, {step})")))
            .map(drop)
    }

    /// `agentBrowserSnapshot`: what the page shows, with a fingerprint that every decision on it carries.
    fn snapshot(&mut self) -> Result<Extra, String> {
        let mut page = Value::Null;
        for _ in 0..10 {
            // A page that is on its way elsewhere answers null or not at all; the next one does.
            page = match self
                .window
                .ask(Do::Script(SNAPSHOT_JS.to_owned()), LOOK_LIMIT)
            {
                Err(why) if why == NO_ANSWER => Value::Null,
                other => other?,
            };
            if !page.is_null() {
                break;
            }
            self.window.sleep(Duration::from_millis(20));
        }
        if !is_browser_page_shape(&page) {
            return Err("the page is still loading".to_owned());
        }
        let print = json!({
            "url": page["url"], "text": page["text"], "actions": page["actions"], "scroll": page["scroll"],
        });
        let hash = Sha256::digest(print.to_string());
        page["fingerprint"] = format!("{hash:x}").into();
        Ok(Map::from_iter([("page".to_owned(), page)]))
    }

    /// `agentBrowserAct`: one step the judge chose, if the page is still the one it was chosen on.
    fn act(&mut self, action: &BrowserAction, fresh: &Value, text: &str) -> Result<(), Failed> {
        let scoped = matches!(
            action.kind,
            BrowserActionKind::Click | BrowserActionKind::Select
        );
        let reference = if scoped {
            json!([fresh["page_key"], fresh["guard"]])
        } else {
            fresh["marker"].clone()
        };
        let live = self.ask(Do::Script(freshness_js(Some(action)).into_owned()))?;
        if live.is_null() || live != reference {
            return Err(stale("page changed since this decision"));
        }
        match action.kind {
            BrowserActionKind::Wait => {
                self.window.sleep(Duration::from_millis(100));
                return Ok(());
            }
            BrowserActionKind::Scroll => self.scroll(action.delta.unwrap_or(0.0))?,
            _ => {
                let at = self.ask(Do::Script(target_js(action)))?;
                let (Some(x), Some(y)) = (at["x"].as_f64(), at["y"].as_f64()) else {
                    return Err(stale("target changed or is covered"));
                };
                // The script has chosen in a select already.
                if action.kind != BrowserActionKind::Select {
                    self.click_at((x.round(), y.round()), Button::Left)?;
                }
                if action.kind == BrowserActionKind::Fill {
                    self.ask(Do::Fill(text.to_owned()))?;
                }
            }
        }
        // The step is done. It may have taken the page elsewhere, which then has nothing to settle.
        match self.window.ask(Do::Script(settle_js(action)), SEEN) {
            Err(why) if why == CLOSED => Err(why.into()),
            _ => Ok(()),
        }
    }

    /// Runs one command other than open and close.
    fn run(&mut self, command: &Value) -> Result<Extra, Failed> {
        let number = |k: &str| command[k].as_f64().unwrap_or(0.0);
        let text = |k: &str| command[k].as_str().unwrap_or_default();
        let none = |()| Extra::new();
        let plain = Failed::from;
        match text("op") {
            "capture" => self.capture().map_err(named("capture")).map_err(plain),
            "scroll" => {
                let dy = command["dy"].as_f64().unwrap_or(800.0);
                let done = self.scroll(dy).map(none);
                done.map_err(named("scroll")).map_err(plain)
            }
            "click" => {
                let button = if text("button") == "right" {
                    Button::Right
                } else {
                    Button::Left
                };
                let done = self.click(number("x"), number("y"), button).map(none);
                done.map_err(named("click")).map_err(plain)
            }
            "drag" => {
                let from = (number("x"), number("y"));
                let done = self.drag(from, (number("toX"), number("toY"))).map(none);
                done.map_err(named("drag")).map_err(plain)
            }
            "keys" => self.keys(text("keys")).map(none).map_err(plain),
            "type" => {
                let mut typed = text("text").replace("\r\n", "\n");
                if command["pressEnter"] == true {
                    typed.push('\n');
                }
                let done = self.input("keyup", |hands| {
                    let keys = hands.ask(Do::Text(typed))?;
                    Ok(keys.as_u64().unwrap_or(0))
                });
                done.map(none).map_err(named("type")).map_err(plain)
            }
            "snapshot" => self.snapshot().map_err(|why| {
                Failed::from(if why == "the page is still loading" {
                    format!("snapshot unavailable: {why}")
                } else {
                    named("snapshot")(why)
                })
            }),
            "act" => {
                let Some(action) = BrowserAction::from_value(&command["action"]) else {
                    return Err("act failed: malformed action".to_owned().into());
                };
                let done = self.act(&action, &command["fresh"], text("text"));
                done.map(none).map_err(|f| Failed {
                    why: if f.stale { f.why } else { named("act")(f.why) },
                    ..f
                })
            }
            _ => Err("unknown browser command".to_owned().into()),
        }
    }
}

#[derive(Clone, Copy)]
enum Button {
    Left,
    Right,
}

/// The body of `/api/browser/result`.
fn result_body(id: &str, done: Result<Extra, Failed>, page: Page) -> Value {
    match done {
        Ok(mut extra) => {
            // The agent is told in the one text it reads of the page; without it a stopped click looks like a dead one.
            let title = match page.stopped {
                Some(Stopped { at, may_open }) if extra.contains_key("png") => {
                    let open = if may_open {
                        "; call browser_open for it if you need it"
                    } else {
                        ""
                    };
                    format!(
                        "{} (LUCID stopped the page from going to {at}{open})",
                        page.title
                    )
                }
                _ => page.title,
            };
            extra.insert("id".to_owned(), id.into());
            extra.insert("ok".to_owned(), true.into());
            extra.insert("title".to_owned(), title.into());
            extra.insert("url".to_owned(), page.url.into());
            Value::Object(extra)
        }
        Err(Failed { why, stale: true }) => {
            json!({ "id": id, "ok": false, "stale": true, "error": why })
        }
        Err(Failed { why, .. }) => json!({ "id": id, "ok": false, "error": why }),
    }
}

/// An open window.
struct Live {
    view: View,
    wake: egui::Context,
    asked: u64,
    page: Page,
    /// Why there is no window any more.
    over: Option<String>,
    /// Its own X was pressed.
    by_user: bool,
}

impl Live {
    fn open(views: &Views, wake: &egui::Context, window: &AgentWindow) -> Self {
        Self {
            view: views.open(Source::Agent(window.clone())),
            wake: wake.clone(),
            asked: 0,
            page: Page::default(),
            over: None,
            by_user: false,
        }
    }

    /// Takes what the window said. The answer to question `n`, when it is among it.
    fn hear(&mut self, n: u64) -> Option<Result<Value, String>> {
        let mut answer = None;
        for event in self.view.events() {
            match event {
                Event::Message(m) => match Said::from_message(m) {
                    Some(Said::Page(page)) => self.page = page,
                    Some(Said::Done(done)) => {
                        self.page = done.page;
                        if done.n == n {
                            answer = Some(done.result);
                        }
                    }
                    _ => {}
                },
                Event::Failed(why) => self.over = Some(why),
                Event::Closed => {
                    self.by_user = true;
                    self.over = Some(CLOSED.to_owned());
                }
                _ => {}
            }
        }
        answer
    }
}

impl Window for Live {
    fn ask(&mut self, what: Do, limit: Duration) -> Result<Value, String> {
        self.asked += 1;
        let n = self.asked;
        self.view.ask(n, what);
        let until = Instant::now() + limit;
        for look in 0_u32.. {
            // The window thread sleeps between its frames, and one is enough to hand the question over. More would
            // take from the page the time in which it answers.
            if look % WAKE_EVERY == 0 {
                self.wake.request_repaint();
            }
            std::thread::sleep(LOOK);
            if let Some(answer) = self.hear(n) {
                return answer;
            }
            if let Some(why) = &self.over {
                return Err(why.clone());
            }
            if Instant::now() > until {
                break;
            }
        }
        Err(NO_ANSWER.to_owned())
    }

    fn page(&self) -> Page {
        self.page.clone()
    }

    fn sleep(&self, how_long: Duration) {
        std::thread::sleep(how_long);
    }
}

/// The loop's side of the window.
struct Browser {
    engine: ApiEngine,
    ctx: egui::Context,
    /// None: this build or this computer has no web view.
    views: Option<Views>,
    window: AgentWindow,
    live: Option<Live>,
    shot_width: Option<u32>,
    shots: u32,
    /// A page has opened in the window, so the engine counts it as open.
    opened: bool,
    /// What the engine and the pill know of the page.
    told: Page,
}

impl Browser {
    /// Posts, and lets a failure be: the engine may be on its way back.
    fn post(&self, path: &str, body: &Value) {
        let _ = self.engine.ask(EngineCall::post(path, body.to_string()));
    }

    /// Does what the window reported since the last look: its X, or a page that moved on.
    fn look(&mut self) {
        let Some(live) = &mut self.live else { return };
        live.hear(0);
        if live.over.is_some() {
            let by_user = live.by_user;
            self.end();
            self.post(
                "/api/browser/status",
                &json!({ "active": false, "closedByUser": by_user }),
            );
            return;
        }
        if live.page != self.told {
            self.told = live.page.clone();
            self.post(
                "/api/browser/status",
                &json!({ "active": true, "title": self.told.title, "url": self.told.url }),
            );
        }
        self.show();
    }

    fn show(&self) {
        let now = self.live.as_ref().map(|live| AgentBrowser {
            title: live.page.title.clone(),
            url: live.page.url.clone(),
            shots: self.shots,
            stopped: live.page.stopped.as_ref().map(|s| StoppedAt {
                host: s.at.clone(),
                may_open: s.may_open,
            }),
        });
        set_agent_browser(&self.ctx, now);
    }

    /// The window goes away.
    fn end(&mut self) {
        self.live = None;
        self.shot_width = None;
        self.shots = 0;
        self.opened = false;
        self.told = Page::default();
        // The host closes it on the window thread.
        self.ctx.request_repaint();
        self.show();
    }

    fn open(&mut self, url: &str) -> Result<Extra, Failed> {
        let web = url.get(..8).is_some_and(|s| {
            let s = s.to_ascii_lowercase();
            s.starts_with("http://") || s == "https://"
        });
        if !web {
            return Err("only http(s) URLs can be opened".to_owned().into());
        }
        let fails = |why: String| {
            if why == CLOSED {
                why
            } else {
                format!("could not load {url}: {why}")
            }
        };
        let Some(views) = &self.views else {
            let why = "this build of LUCID has no web view to show it in";
            return Err(fails(why.to_owned()).into());
        };
        let live = self
            .live
            .get_or_insert_with(|| Live::open(views, &self.ctx, &self.window));
        let done = live.ask(Do::Load(url.to_owned()), OPEN_LIMIT);
        // Its coordinates were of the page before.
        self.shot_width = None;
        self.opened |= done.is_ok();
        done.map(|_| Extra::new())
            .map_err(fails)
            .map_err(Failed::from)
    }

    fn run(&mut self, command: &Value) {
        let Some(id) = command["id"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        let done = match command["op"].as_str() {
            Some("open") => self.open(command["url"].as_str().unwrap_or_default()),
            Some("close") => {
                self.end();
                self.post("/api/browser/result", &json!({ "id": id, "ok": true }));
                let closed = json!({ "active": false, "closedByUser": false });
                return self.post("/api/browser/status", &closed);
            }
            _ => match &mut self.live {
                Some(window) => Hands {
                    window,
                    shot_width: &mut self.shot_width,
                }
                .run(command),
                None => Err(CLOSED.to_owned().into()),
            },
        };
        if done.as_ref().is_ok_and(|extra| extra.contains_key("png")) {
            self.shots += 1;
        }
        let page = self.live.as_ref().map(Window::page).unwrap_or_default();
        if !self.opened && self.live.as_ref().is_some_and(|live| live.over.is_none()) {
            // The first page did not open. The engine says now that there is no window, so there is none: one left over
            // could not be closed by the agent or from the chat. An end by the user is told below.
            self.end();
        }
        self.post("/api/browser/result", &result_body(id, done, page));
        self.look();
    }

    fn tick(&mut self) {
        // The port may be another program's until the engine is known, and the agent of an engine that ended is gone.
        if !self.engine.is_running() {
            if self.live.is_some() {
                self.end();
            }
            return;
        }
        self.look();
        let Ok(body) = self.engine.ask(EngineCall::get("/api/browser/commands")) else {
            return;
        };
        let Ok(mut body) = lucid_base::json::parse(&body) else {
            return;
        };
        let Value::Array(commands) = body["data"]["commands"].take() else {
            return;
        };
        for command in commands {
            self.run(&command);
        }
    }
}

/// Where the agent's window opens: LUCID's own, once it is there, and its web views when it has any.
pub(crate) type Seat = OnceLock<(egui::Context, Option<Views>)>;

/// Serves the agent's browser until the app ends.
pub(crate) fn serve(engine: ApiEngine, seat: &Seat, window: AgentWindow, ending: &AtomicBool) {
    let goes_on = || {
        std::thread::sleep(TICK);
        !ending.load(Ordering::SeqCst)
    };
    let (ctx, views) = loop {
        if !goes_on() {
            return;
        }
        if let Some(seat) = seat.get() {
            break seat.clone();
        }
    };
    let mut browser = Browser {
        engine,
        ctx,
        views,
        window,
        live: None,
        shot_width: None,
        shots: 0,
        opened: false,
        told: Page::default(),
    };
    while goes_on() {
        browser.tick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that notes what is asked of it and answers its scripts from `scripts`, in order.
    #[derive(Default)]
    struct Fake {
        asked: Vec<Do>,
        scripts: Vec<Value>,
        fails: Option<&'static str>,
        page: Page,
    }

    impl Window for Fake {
        fn ask(&mut self, what: Do, _: Duration) -> Result<Value, String> {
            if let Some(why) = self.fails {
                return Err(why.to_owned());
            }
            let answer = match &what {
                Do::Size => json!([1180.0, 800.0]),
                Do::Shot(_) => json!({ "png": "iVBOR", "width": 1100 }),
                // The waits around input and the flash are not of the test.
                Do::Script(js) if js.contains("__lucidSeen") || js.contains("snap-flash") => {
                    return Ok(Value::Null);
                }
                Do::Script(_) if !self.scripts.is_empty() => self.scripts.remove(0),
                _ => Value::Null,
            };
            self.asked.push(what);
            Ok(answer)
        }

        fn page(&self) -> Page {
            self.page.clone()
        }

        fn sleep(&self, _: Duration) {}
    }

    fn run(
        page: &mut Fake,
        shot: Option<u32>,
        command: &Value,
    ) -> (Result<Extra, Failed>, Option<u32>) {
        let mut shot = shot;
        let done = Hands {
            window: page,
            shot_width: &mut shot,
        }
        .run(command);
        (done, shot)
    }

    fn mice(page: &Fake) -> Vec<(Mouse, f64, f64)> {
        let mouse = |d: &Do| match d {
            Do::Mouse(m, x, y) => Some((*m, *x, *y)),
            _ => None,
        };
        page.asked.iter().filter_map(mouse).collect()
    }

    fn why(done: Result<Extra, Failed>) -> String {
        done.expect_err("a failure").why
    }

    #[test]
    fn a_click_aims_in_the_picture_the_agent_has() {
        let mut page = Fake::default();
        let click = json!({ "op": "click", "x": 550.0, "y": 100.0 });
        // 1180 points seen as 1100 pixels.
        run(&mut page, Some(1100), &click).0.expect("clicked");
        assert_eq!(
            mice(&page),
            [
                (Mouse::Move, 590.0, 107.0),
                (Mouse::LeftDown, 590.0, 107.0),
                (Mouse::LeftUp, 590.0, 107.0)
            ]
        );
        // Without a picture the point is one of the page already.
        let mut page = Fake::default();
        run(&mut page, None, &click).0.expect("clicked");
        assert_eq!(mice(&page)[1], (Mouse::LeftDown, 550.0, 100.0));
        // Outside: the last pixel, never past the page.
        let mut page = Fake::default();
        let far = json!({ "op": "click", "x": 99_999, "y": 99_999, "button": "right" });
        run(&mut page, Some(1100), &far).0.expect("clicked");
        assert_eq!(mice(&page)[1], (Mouse::RightDown, 1179.0, 799.0));
    }

    #[test]
    fn a_picture_sets_the_scale_and_comes_as_a_data_url() {
        let mut page = Fake::default();
        let (done, shot) = run(&mut page, None, &json!({ "op": "capture" }));
        assert_eq!(
            done.expect("a picture")["png"],
            "data:image/png;base64,iVBOR"
        );
        assert_eq!(shot, Some(1100));
        assert_eq!(page.asked, [Do::Shot(1100)]);
    }

    #[test]
    fn a_drag_travels_in_ten_moves_and_rests_before_the_drop() {
        let mut page = Fake::default();
        let drag = json!({ "op": "drag", "x": 100, "y": 50, "toX": 200, "toY": 50 });
        run(&mut page, None, &drag).0.expect("dragged");
        let mice = mice(&page);
        assert_eq!(mice.len(), 16);
        assert_eq!(mice[1], (Mouse::LeftDown, 100.0, 50.0));
        assert_eq!(mice[2], (Mouse::Drag, 110.0, 50.0));
        assert_eq!(mice[11], (Mouse::Drag, 200.0, 50.0));
        // It rests there before the button comes up.
        assert_eq!(mice[12..15], [(Mouse::Drag, 200.0, 50.0); 3]);
        assert_eq!(mice[15], (Mouse::LeftUp, 200.0, 50.0));
    }

    #[test]
    fn keys_text_and_scroll_say_what_reaches_the_page() {
        let mut page = Fake::default();
        run(&mut page, None, &json!({ "op": "keys", "keys": "ctrl+a" }))
            .0
            .expect("pressed");
        run(
            &mut page,
            None,
            &json!({ "op": "type", "text": "a\r\nb", "pressEnter": true }),
        )
        .0
        .expect("typed");
        run(&mut page, None, &json!({ "op": "scroll", "dy": -1e9 }))
            .0
            .expect("scrolled");
        run(&mut page, None, &json!({ "op": "scroll" }))
            .0
            .expect("scrolled");
        assert_eq!(
            page.asked,
            [
                Do::Key("a".into(), vec![Modifier::Control]),
                Do::Text("a\nb\n".into()),
                Do::Script("void window.scrollBy(0, -20000)".into()),
                Do::Script("void window.scrollBy(0, 800)".into()),
            ]
        );
        let unknown = why(run(&mut page, None, &json!({ "op": "keys", "keys": "pgdown" })).0);
        assert!(unknown.starts_with("unknown key"), "{unknown}");
        assert_eq!(page.asked.len(), 4, "an unknown key presses nothing");
    }

    #[test]
    fn errors_have_the_old_apps_words() {
        for (command, words) in [
            (json!({ "op": "capture" }), "capture failed: x"),
            (json!({ "op": "scroll" }), "scroll failed: x"),
            (json!({ "op": "click" }), "click failed: x"),
            (json!({ "op": "drag" }), "drag failed: x"),
            (
                json!({ "op": "keys", "keys": "Tab" }),
                "key press failed: x",
            ),
            (json!({ "op": "type", "text": "a" }), "type failed: x"),
            (json!({ "op": "snapshot" }), "snapshot failed: x"),
            (json!({ "op": "act" }), "act failed: malformed action"),
            (json!({ "op": "fly" }), "unknown browser command"),
            (json!({}), "unknown browser command"),
        ] {
            let mut page = Fake {
                fails: Some("x"),
                ..Fake::default()
            };
            assert_eq!(why(run(&mut page, None, &command).0), words);
        }
        // The user's X is no failure of the step.
        let mut page = Fake {
            fails: Some(CLOSED),
            ..Fake::default()
        };
        assert_eq!(
            why(run(&mut page, None, &json!({ "op": "click" })).0),
            "browser closed by user"
        );
    }

    fn snapshot() -> Value {
        json!({ "url": "https://x/", "title": "X", "w": 1, "h": 1, "text": "t", "scroll": { "y": 0, "height": 9 },
            "actions": [], "marker": [1], "page_key": [2], "guards": {}, "omitted_actions": 0 })
    }

    #[test]
    fn a_snapshot_waits_for_the_page_and_carries_a_fingerprint() {
        let mut page = Fake {
            scripts: vec![Value::Null, snapshot()],
            ..Fake::default()
        };
        let done = run(&mut page, None, &json!({ "op": "snapshot" }))
            .0
            .expect("a snapshot");
        let print = done["page"]["fingerprint"]
            .as_str()
            .expect("text")
            .to_owned();
        assert_eq!(print.len(), 64, "{print}");
        let mut other = snapshot();
        other["text"] = "u".into();
        let mut page = Fake {
            scripts: vec![other],
            ..Fake::default()
        };
        let done = run(&mut page, None, &json!({ "op": "snapshot" }))
            .0
            .expect("a snapshot");
        assert_ne!(done["page"]["fingerprint"], print);
        let loading = why(run(&mut Fake::default(), None, &json!({ "op": "snapshot" })).0);
        assert_eq!(loading, "snapshot unavailable: the page is still loading");
    }

    fn act(kind: &str, scripts: Vec<Value>, fresh: &Value) -> (Fake, Result<Extra, Failed>) {
        let mut page = Fake {
            scripts,
            ..Fake::default()
        };
        let action = json!({ "id": "e1", "kind": kind, "label": "L", "node": 3, "delta": 560.0 });
        let command = json!({ "op": "act", "action": action, "fresh": fresh, "text": "new" });
        let done = run(&mut page, Some(1100), &command).0;
        (page, done)
    }

    #[test]
    fn a_step_on_a_page_that_changed_does_nothing() {
        let scoped = json!({ "page_key": [2], "guard": ["g"] });
        for (kind, live, fresh) in [
            ("click", json!([[2], ["other"]]), scoped.clone()),
            ("click", Value::Null, scoped.clone()),
            ("fill", json!([1]), json!({ "marker": [2] })),
            ("wait", Value::Null, json!({})),
            // Nothing to compare with is no agreement.
            ("fill", Value::Null, Value::Null),
        ] {
            let (page, done) = act(kind, vec![live], &fresh);
            assert_eq!(
                done,
                Err(stale("page changed since this decision")),
                "{kind}"
            );
            assert_eq!(page.asked.len(), 1, "{kind}: only the look");
        }
        let (page, done) = act("click", vec![json!([[2], ["g"]]), Value::Null], &scoped);
        assert_eq!(done, Err(stale("target changed or is covered")));
        assert_eq!(mice(&page).len(), 0);
    }

    #[test]
    fn a_step_clicks_where_the_page_says_and_not_in_the_pictures_scale() {
        let at = json!({ "x": 500.4, "y": 20.0 });
        let scoped = json!({ "page_key": [2], "guard": ["g"] });
        let (page, done) = act("click", vec![json!([[2], ["g"]]), at.clone()], &scoped);
        done.expect("done");
        assert_eq!(mice(&page)[1], (Mouse::LeftDown, 500.0, 20.0));
        let (page, done) = act(
            "fill",
            vec![json!([1]), at.clone()],
            &json!({ "marker": [1] }),
        );
        done.expect("done");
        assert_eq!(mice(&page).len(), 3);
        assert!(page.asked.contains(&Do::Fill("new".into())));
        // The page's own script chose in the select already.
        let (page, done) = act("select", vec![json!([[2], ["g"]]), at], &scoped);
        done.expect("done");
        assert_eq!(mice(&page).len(), 0);
    }

    #[test]
    fn an_answer_has_what_the_route_reads() {
        let page = Page::default;
        let mut shown = page();
        shown.title = "T".into();
        shown.url = "https://x/".into();
        let ok = result_body("b1", Ok(Extra::new()), shown.clone());
        assert_eq!(
            ok,
            json!({ "id": "b1", "ok": true, "title": "T", "url": "https://x/" })
        );
        assert_eq!(
            result_body("b2", Err(stale("s")), page()),
            json!({ "id": "b2", "ok": false, "stale": true, "error": "s" })
        );
        assert_eq!(
            result_body("b3", Err("e".to_owned().into()), page()),
            json!({ "id": "b3", "ok": false, "error": "e" })
        );
        // Only a picture's text reaches the agent, so that is where a stopped navigation is told.
        shown.stopped = Some(Stopped {
            at: "localhost:3000".into(),
            may_open: true,
        });
        let png = Map::from_iter([("png".to_owned(), "data:".into())]);
        let told = result_body("b4", Ok(png), shown);
        let title = told["title"].as_str().expect("text");
        assert!(
            title.contains("localhost:3000") && title.contains("browser_open"),
            "{title}"
        );
    }
}

/// With a real web view (`winit`, for the window's handle, is a dependency on Linux only).
#[cfg(test)]
#[cfg(target_os = "linux")]
mod real {
    use super::*;

    /// LUCID's own window, which the agent's is not asked for.
    struct NoWindow;

    impl winit::raw_window_handle::HasWindowHandle for NoWindow {
        fn window_handle(
            &self,
        ) -> Result<winit::raw_window_handle::WindowHandle<'_>, winit::raw_window_handle::HandleError>
        {
            Err(winit::raw_window_handle::HandleError::Unavailable)
        }
    }

    /// The steps of `browser_run` on a real page in a real window. It needs a build with the web view and a screen:
    /// `RUSTFLAGS="--cfg lucid_webkitgtk" xvfb-run cargo test -p lucid-app a_goal_is_worked -- --ignored`.
    #[test]
    #[ignore = "needs a web view and a screen"]
    fn a_goal_is_worked_on_a_real_page() {
        use std::io::{Read as _, Write as _};

        const PAGE: &str = "<title>Trip</title><form><input id=from aria-label=From>\
            <select id=class aria-label=Class><option value=a>First</option><option value=b>Second</option></select>\
            <button id=go type=button onclick=\"this.textContent='Gone'\">Go</button></form>\
            <div id=lid style='display:none;position:fixed;inset:0;background:#fff'></div>\
            <p style='margin-top:3000px'>End</p>";
        let site = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}/", site.local_addr().expect("address"));
        std::thread::spawn(move || {
            for mut stream in site.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close";
                let _ = write!(
                    stream,
                    "{head}\r\nContent-Length: {}\r\n\r\n{PAGE}",
                    PAGE.len()
                );
            }
        });

        let views = Views::default();
        let mut host = lucid_webview::host::Host::new(views.clone(), std::sync::Arc::new(|| ()))
            .expect("a build with the web view");
        let worker = std::thread::spawn(move || goal(&views, &url));
        while !worker.is_finished() {
            host.run(&NoWindow);
            std::thread::sleep(Duration::from_millis(2));
        }
        if let Err(why) = worker.join() {
            std::panic::resume_unwind(why);
        }
    }

    /// The other side of [`a_goal_is_worked_on_a_real_page`].
    fn goal(views: &Views, url: &str) {
        let store = std::env::temp_dir().join(format!("lucid-agent-goal-{}", std::process::id()));
        let window = AgentWindow {
            engine_port: 9,
            store: store.clone(),
        };
        let mut live = Live::open(views, &egui::Context::default(), &window);
        live.ask(Do::Load(url.to_owned()), OPEN_LIMIT)
            .expect("loads");
        let mut shot = None;
        let mut step = |live: &mut Live, command: &Value| {
            Hands {
                window: live,
                shot_width: &mut shot,
            }
            .run(command)
        };
        let look = |step: &mut dyn FnMut(&mut Live, &Value) -> Result<Extra, Failed>,
                    live: &mut Live| {
            step(live, &json!({ "op": "snapshot" })).expect("a snapshot")["page"].clone()
        };
        let find = |page: &Value, kind: &str, label: &str| {
            let all = page["actions"].as_array().expect("actions");
            let one = all
                .iter()
                .find(|a| a["kind"] == kind && a["label"] == label);
            one.unwrap_or_else(|| panic!("no {kind} {label} in {all:?}"))
                .clone()
        };
        // As `freshnessOf` in the tool.
        let act = |page: &Value, action: &Value| {
            let node = action["node"].to_string();
            let fresh = if action["kind"] == "click" || action["kind"] == "select" {
                json!({ "page_key": page["page_key"], "guard": page["guards"][&node] })
            } else {
                json!({ "marker": page["marker"] })
            };
            json!({ "op": "act", "action": action, "fresh": fresh, "text": "Z\u{fc}rich" })
        };

        let page = look(&mut step, &mut live);
        assert_eq!(page["title"], "Trip");
        step(&mut live, &act(&page, &find(&page, "fill", "From"))).expect("filled");
        let old = page;
        let page = look(&mut step, &mut live);
        assert_eq!(find(&page, "fill", "From")["value"], "Z\u{fc}rich");
        assert_ne!(page["fingerprint"], old["fingerprint"]);
        // Decided on the page before: nothing is done.
        let late = step(&mut live, &act(&old, &find(&old, "click", "Go")));
        assert_eq!(late, Err(stale("page changed since this decision")));

        step(
            &mut live,
            &act(&page, &find(&page, "select", "Class -> Second")),
        )
        .expect("chosen");
        let page = look(&mut step, &mut live);
        find(&page, "select", "Class -> First");
        step(&mut live, &act(&page, &find(&page, "click", "Go"))).expect("clicked");
        let page = look(&mut step, &mut live);
        let gone = find(&page, "click", "Gone");
        step(
            &mut live,
            &act(&page, &find(&page, "scroll", "Scroll down")),
        )
        .expect("scrolled");
        let page = look(&mut step, &mut live);
        assert_eq!(page["scroll"]["y"], 560);
        step(&mut live, &act(&page, &find(&page, "scroll", "Scroll up"))).expect("scrolled");

        // Something lies over the button: it is not pressed.
        let page = look(&mut step, &mut live);
        let cover = "void (document.getElementById('lid').style.display = 'block')";
        live.ask(Do::Script(cover.to_owned()), LIMIT)
            .expect("covered");
        let covered = step(&mut live, &act(&page, &gone));
        assert_eq!(covered, Err(stale("target changed or is covered")));
        let _ = std::fs::remove_dir_all(store);
    }
}
