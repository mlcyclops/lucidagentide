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
use lucid_ui::areas::chat::agent_browser::{AgentBrowser, set_agent_browser, take_close_asked};
use lucid_ui::areas::{Engine as _, EngineCall};
use lucid_ui::engine::ApiEngine;
use lucid_webview::agent::{AgentWindow, Do, FLASH, Modifier, Mouse, Page, Said, Shot};
use lucid_webview::views::{Event, Source, View, Views};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

/// `startAgentBrowserLoop`.
const TICK: Duration = Duration::from_millis(500);
/// How often the answer of the window is looked for. A thread of its own waits here, and only during a command.
const LOOK: Duration = Duration::from_millis(8);
/// The window thread is woken again after so many looks, should it have missed the first time.
const WAKE_EVERY: u32 = 32;
/// How long the engine may take to hand over its commands. It has them no more once it answers, so a call that is given
/// up loses them. It answers nothing while it runs a program and waits for it, 45 s at most (`readMxcProbe`, then
/// `mxcRoundTripProbe` in `desktop/mxc_runtime.ts`).
const COMMANDS_LIMIT: Duration = Duration::from_secs(50);
/// The widest picture the agent gets.
const WIDEST: u32 = 1100;
/// The moves of a drag (`agentBrowserDrag`).
const STEPS: u32 = 10;
/// The moves on the spot at its end, and the wait after each. A target has to have answered the last move before the
/// button comes up, or the desktop's drag and drop takes the drag as given up.
const HOLD: (u32, Duration) = (3, Duration::from_millis(50));
/// The user closed the window: the words of the old app and of the engine.
const CLOSED: &str = "browser closed by user";
/// It was closed from the chat or by the agent: the engine's words.
const ENDED: &str = "browser window closed";
/// How long a command may take: a second less than the engine waits for its answer (`waitBrowserResult` in
/// `desktop/dev.ts`), because the command was on its way here. Nobody hears a later answer, the agent has been told that
/// it failed, and the commands behind it would wait.
fn limit(op: &str) -> Duration {
    Duration::from_secs(match op {
        "open" => 19,
        "type" | "drag" | "act" => 14,
        _ => 9,
    })
}

/// How long one look at the page may take.
const LOOK_LIMIT: Duration = Duration::from_millis(800);
const NO_ANSWER: &str = "the browser window did not answer in time";

/// How long the page may take to get ready for input. One that is on its way elsewhere never is, and the input would go to
/// the page that comes next.
const READY: Duration = Duration::from_secs(2);
const NOT_READY: &str = "the page did not answer, so nothing was pressed or typed";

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

/// Whether the window is gone, which is told as it is.
fn is_end(why: &str) -> bool {
    why == CLOSED || why == ENDED
}

/// `x failed: why`, but an end of the window is told as it is.
fn named(what: &str) -> impl Fn(String) -> String + '_ {
    move |why| {
        if is_end(&why) {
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
    /// The end of the command's time, whatever it still has to do.
    until: Instant,
}

impl<W: Window> Hands<'_, W> {
    fn ask(&mut self, what: Do) -> Result<Value, String> {
        self.ask_for(what, Duration::MAX)
    }

    /// Asks and waits at most `limit`, and never past the end of the command.
    fn ask_for(&mut self, what: Do, limit: Duration) -> Result<Value, String> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(NO_ANSWER.to_owned());
        }
        self.window.ask(what, limit.min(left))
    }

    /// Has the page count `event`s. The error says that no input may follow.
    fn ready(&mut self, event: &str) -> Result<(), String> {
        match self.ask_for(Do::Script(arm(event)), READY) {
            Err(why) if why == NO_ANSWER => Err(NOT_READY.to_owned()),
            done => done.map(drop),
        }
    }

    /// Gives input and waits until the page has it: as many of `event` as `give` says.
    fn input(
        &mut self,
        event: &str,
        give: impl FnOnce(&mut Self) -> Result<u64, String>,
    ) -> Result<(), String> {
        self.ready(event)?;
        let times = give(self)?;
        let limit = (SEEN + SEEN_KEY * u32::try_from(times).unwrap_or(0)).min(SEEN_MOST);
        match self.ask_for(Do::Script(seen(times, limit)), limit + SEEN) {
            Err(why) if is_end(&why) => Err(why),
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
        let mut pressed = false;
        let done = self.input("mouseup", |hands| {
            hands.ask(Do::Mouse(Mouse::Move, x, y))?;
            pressed = true;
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
        });
        if done.is_err() && pressed {
            // Cut short: the button does not stay down.
            let up = Do::Mouse(Mouse::LeftUp, to_x, to_y);
            let _ = self.window.ask(up, Duration::ZERO);
        }
        done
    }

    /// `agentBrowserKeys`. The combo is read here again: what reaches the page is decided at the window.
    fn keys(&mut self, keys: &str) -> Result<(), String> {
        let mut combo = parse_key_combo(keys)?;
        // `Control+A` is the key A with Control. A capital would be typed with Shift.
        if !combo.modifiers.is_empty() && !combo.modifiers.contains(&KeyModifier::Shift) {
            combo.key_code = match combo.key_code.as_bytes() {
                [letter] => char::from(letter.to_ascii_lowercase()).to_string(),
                _ => combo.key_code,
            };
        }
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
        let (mut page, mut last) = (Value::Null, None);
        for _ in 0..10 {
            // A page that is on its way elsewhere answers null, an error or not at all; the next one does.
            match self.ask_for(Do::Script(SNAPSHOT_JS.to_owned()), LOOK_LIMIT) {
                Ok(seen) => (page, last) = (seen, None),
                Err(why) if is_end(&why) => return Err(why),
                Err(why) => last = Some(why).filter(|why| why != NO_ANSWER),
            }
            if !page.is_null() {
                break;
            }
            self.window.sleep(Duration::from_millis(20));
        }
        if !is_browser_page_shape(&page) {
            return Err(last.unwrap_or_else(|| "the page is still loading".to_owned()));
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
                // The next decision is made on the page that has come.
                let left = |why: String| match why.as_str() {
                    NOT_READY => stale(NOT_READY),
                    _ => why.into(),
                };
                // The script has chosen in a select already.
                if action.kind != BrowserActionKind::Select {
                    self.click_at((x.round(), y.round()), Button::Left)
                        .map_err(left)?;
                }
                if action.kind == BrowserActionKind::Fill {
                    // The click may have led elsewhere.
                    self.ready("input").map_err(left)?;
                    self.ask(Do::Fill(text.to_owned()))?;
                }
            }
        }
        // The step is done. It may have taken the page elsewhere, which then has nothing to settle.
        match self.ask_for(Do::Script(settle_js(action)), SEEN) {
            Err(why) if is_end(&why) => Err(why.into()),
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
            // The title is the one text of the page that the agent reads; without this a link that was not followed looks
            // like a dead one.
            let title = match page.stopped {
                Some(at) if extra.contains_key("png") => {
                    format!("{} (LUCID did not open {at})", page.title)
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
            if self.over.is_none() && take_close_asked(&self.wake) {
                self.over = Some(ENDED.to_owned());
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

/// The engine, as far as the browser needs it.
trait Mailbox {
    /// Whether it is ours and answers.
    fn is_up(&self) -> bool;
    /// The body of its answer.
    fn ask(&self, call: EngineCall) -> Option<String>;
    /// As `ask`, for an answer that may take until `limit`. `meanwhile` runs again and again until it is there.
    fn ask_while(
        &self,
        call: EngineCall,
        limit: Duration,
        meanwhile: &mut dyn FnMut(),
    ) -> Option<String>;
}

impl Mailbox for ApiEngine {
    fn is_up(&self) -> bool {
        self.is_running()
    }

    fn ask(&self, call: EngineCall) -> Option<String> {
        self.ask(call).ok()
    }

    fn ask_while(
        &self,
        call: EngineCall,
        limit: Duration,
        meanwhile: &mut dyn FnMut(),
    ) -> Option<String> {
        self.ask_while(call, limit, meanwhile).ok()
    }
}

/// Switches the browser on where it has not been tried by hand yet: set to `1`.
const TRY_IT: &str = "LUCID_AGENT_BROWSER";

/// Why the browser does not open on this system yet, when nobody has gone through its list there (`PORTING.md` of
/// `lucid-webview`).
fn not_yet(os: &str, try_it: Option<&str>) -> Option<&'static str> {
    match os {
        _ if try_it == Some("1") => None,
        "windows" => Some("the agent's browser is not available on Windows yet"),
        "macos" => Some("the agent's browser is not available on macOS yet"),
        _ => None,
    }
}

/// The loop's side of the window.
struct Browser<E> {
    engine: E,
    not_yet: Option<&'static str>,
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
    /// The window has ended and the engine does not know it yet: whether by its own X.
    untold: Option<bool>,
}

impl<E: Mailbox + Clone> Browser<E> {
    /// Posts, and lets a failure be: the engine may be on its way back.
    fn post(&self, path: &str, body: &Value) {
        let _ = self.engine.ask(EngineCall::post(path, body.to_string()));
    }

    /// Hears the window and takes away one that has ended, without a word to the engine.
    fn notice(&mut self) {
        let Some(live) = &mut self.live else { return };
        live.hear(0);
        if live.over.is_none() && take_close_asked(&self.ctx) {
            live.over = Some(ENDED.to_owned());
        }
        if live.over.is_some() {
            self.untold = Some(live.by_user);
            self.end();
        }
    }

    /// Does what the window reported since the last look: its X, or a page that moved on.
    fn look(&mut self) {
        self.notice();
        if let Some(by_user) = self.untold.take() {
            self.post(
                "/api/browser/status",
                &json!({ "active": false, "closedByUser": by_user }),
            );
        }
        let Some(live) = &self.live else { return };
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
            stopped: live.page.stopped.clone(),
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
        if let Some(why) = self.not_yet {
            return Err(why.to_owned().into());
        }
        let web = url.get(..8).is_some_and(|s| {
            let s = s.to_ascii_lowercase();
            s.starts_with("http://") || s == "https://"
        });
        if !web {
            return Err("only http(s) URLs can be opened".to_owned().into());
        }
        let fails = |why: String| {
            if is_end(&why) {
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
        let done = live.ask(Do::Load(url.to_owned()), limit("open"));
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
                    until: Instant::now() + limit(command["op"].as_str().unwrap_or_default()),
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
        if !self.engine.is_up() {
            if self.live.is_some() {
                self.end();
            }
            return;
        }
        self.look();
        let commands = self.commands();
        // The window ended while the engine took its time: what it hands over now was meant for that window, and an
        // `open` among it does not undo the user's X.
        if let Some(by_user) = self.untold {
            self.look();
            let why = if by_user { CLOSED } else { ENDED };
            for id in commands.iter().filter_map(|c| c["id"].as_str()) {
                let failed = Err(why.to_owned().into());
                self.post(
                    "/api/browser/result",
                    &result_body(id, failed, Page::default()),
                );
            }
            return;
        }
        if commands.is_empty() {
            self.compare();
        }
        for command in commands {
            self.run(&command);
        }
    }

    /// The commands that wait at the engine, which has them no more then.
    fn commands(&mut self) -> Vec<Value> {
        let call = EngineCall::get("/api/browser/commands");
        let engine = self.engine.clone();
        let body = engine.ask_while(call, COMMANDS_LIMIT, &mut || self.notice());
        let body = body.and_then(|body| lucid_base::json::parse(&body).ok());
        match body.map(|mut body| body["data"]["commands"].take()) {
            Some(Value::Array(commands)) => commands,
            _ => Vec::new(),
        }
    }

    /// Closes a window the engine counts as closed. It says so when it could not wait longer for a page, for a close or
    /// for this program, and then it queues nothing more for the window, not even a close.
    fn compare(&mut self) {
        if !self.opened {
            return;
        }
        let body = self.engine.ask(EngineCall::get("/api/browser/status"));
        let body = body.and_then(|body| lucid_base::json::parse(&body).ok());
        if body.is_some_and(|body| body["data"]["active"] == false) {
            self.end();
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
    let try_it = std::env::var(TRY_IT).ok();
    let mut browser = Browser {
        engine,
        not_yet: not_yet(std::env::consts::OS, try_it.as_deref()),
        ctx,
        views,
        window,
        live: None,
        shot_width: None,
        shots: 0,
        opened: false,
        told: Page::default(),
        untold: None,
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
        /// Another page is coming: no script of the waits around input is answered.
        leaving: bool,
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
                Do::Script(js) if self.leaving && js.contains("__lucidSeen") => {
                    return Err(NO_ANSWER.to_owned());
                }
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
            until: Instant::now() + limit("act"),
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

    /// What would be pressed then lands on the page that comes next.
    #[test]
    fn a_page_that_does_not_answer_gets_no_input() {
        for command in [
            json!({ "op": "click", "x": 1, "y": 1 }),
            json!({ "op": "drag", "x": 1, "y": 1, "toX": 9, "toY": 9 }),
            json!({ "op": "keys", "keys": "Enter" }),
            json!({ "op": "type", "text": "a" }),
        ] {
            let mut page = Fake {
                leaving: true,
                ..Fake::default()
            };
            let why = why(run(&mut page, None, &command).0);
            assert!(why.contains("nothing was pressed or typed"), "{why}");
            let input = |d: &Do| !matches!(d, Do::Size);
            assert!(!page.asked.iter().any(input), "{command}: {:?}", page.asked);
        }
        // A step of `browser_run` looks at the page again and decides anew.
        let mut page = Fake {
            leaving: true,
            scripts: vec![json!([[2], ["g"]]), json!({ "x": 5, "y": 5 })],
            ..Fake::default()
        };
        let action = json!({ "id": "e1", "kind": "click", "label": "L", "node": 3 });
        let fresh = json!({ "page_key": [2], "guard": ["g"] });
        let command = json!({ "op": "act", "action": action, "fresh": fresh, "text": "" });
        let done = run(&mut page, None, &command).0;
        assert!(done.expect_err("not done").stale);
        assert_eq!(mice(&page), []);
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
    fn a_capital_in_a_shortcut_is_the_key_and_not_shift() {
        let press = |keys: &str| {
            let mut page = Fake::default();
            run(&mut page, None, &json!({ "op": "keys", "keys": keys }))
                .0
                .expect("pressed");
            page.asked.remove(0)
        };
        let key = |key: &str, held: &[Modifier]| Do::Key(key.into(), held.to_vec());
        assert_eq!(press("Control+A"), key("a", &[Modifier::Control]));
        assert_eq!(press("Meta+C"), key("c", &[Modifier::Meta]));
        assert_eq!(
            press("Control+Shift+T"),
            key("T", &[Modifier::Control, Modifier::Shift])
        );
        assert_eq!(press("A"), key("A", &[]), "typed as it is");
        assert_eq!(press("Alt+F4"), key("F4", &[Modifier::Alt]));
    }

    #[test]
    fn a_command_whose_time_is_over_does_nothing_more() {
        let mut page = Fake::default();
        let mut shot = None;
        let done = Hands {
            window: &mut page,
            shot_width: &mut shot,
            until: Instant::now(),
        }
        .run(&json!({ "op": "drag", "x": 1, "y": 1, "toX": 9, "toY": 9 }));
        assert_eq!(why(done), format!("drag failed: {NO_ANSWER}"));
        assert_eq!(page.asked, [], "the page is not touched");
        // Each limit ends before the engine's (`desktop/dev.ts`).
        for (op, engine) in [
            ("open", 20),
            ("type", 15),
            ("drag", 15),
            ("act", 15),
            ("click", 10),
            ("capture", 10),
        ] {
            assert!(limit(op) < Duration::from_secs(engine), "{op}");
        }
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
        shown.stopped = Some("localhost:3000".into());
        let png = Map::from_iter([("png".to_owned(), "data:".into())]);
        let told = result_body("b4", Ok(png), shown);
        assert_eq!(told["title"], "T (LUCID did not open localhost:3000)");
    }
}

/// The loop between a scripted engine and a scripted window.
#[cfg(test)]
mod between {
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;

    use lucid_ui::areas::Method;
    use lucid_ui::areas::chat::agent_browser::ask_to_close;
    use lucid_webview::agent::Done;
    use lucid_webview::views::Command;

    use super::*;

    /// The engine's mailbox as `desktop/browser_control.ts` and its routes have it.
    #[derive(Default)]
    struct Post {
        down: bool,
        /// It answers nothing.
        stalled: bool,
        queue: Vec<Value>,
        active: bool,
        posts: Vec<(String, Value)>,
        calls: usize,
    }

    #[derive(Clone, Default)]
    struct Engine(Arc<Mutex<Post>>);

    impl Engine {
        fn with<R>(&self, f: impl FnOnce(&mut Post) -> R) -> R {
            f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
        }

        /// The one result of command `id`.
        fn result(&self, id: &str) -> Value {
            self.with(|b| {
                let mut found = b
                    .posts
                    .iter()
                    .filter(|(p, v)| p.ends_with("/result") && v["id"] == id);
                let one = found
                    .next()
                    .unwrap_or_else(|| panic!("no result for {id}"))
                    .1
                    .clone();
                assert!(found.next().is_none(), "{id} answered twice");
                one
            })
        }

        fn ends(&self) -> Vec<Value> {
            self.with(|b| {
                let ends = b
                    .posts
                    .iter()
                    .filter(|(p, v)| p.ends_with("/status") && v["active"] == false);
                ends.map(|(_, v)| v["closedByUser"].clone()).collect()
            })
        }
    }

    impl Mailbox for Engine {
        fn is_up(&self) -> bool {
            !self.with(|b| b.down)
        }

        fn ask(&self, call: EngineCall) -> Option<String> {
            self.with(|b| {
                b.calls += 1;
                if call.method == Method::Get {
                    return Some(if call.path.ends_with("/commands") {
                        let commands = std::mem::take(&mut b.queue);
                        json!({ "ok": true, "data": { "commands": commands } }).to_string()
                    } else {
                        json!({ "ok": true, "data": { "active": b.active } }).to_string()
                    });
                }
                let body: Value = serde_json::from_str(&call.body?).ok()?;
                if body["active"] == false {
                    b.active = false;
                }
                b.posts.push((call.path, body));
                Some("{}".to_owned())
            })
        }

        fn ask_while(
            &self,
            call: EngineCall,
            limit: Duration,
            meanwhile: &mut dyn FnMut(),
        ) -> Option<String> {
            let until = Instant::now() + limit;
            while self.with(|b| b.stalled) {
                if Instant::now() > until {
                    return None;
                }
                meanwhile();
                std::thread::sleep(Duration::from_millis(5));
            }
            self.ask(call)
        }
    }

    /// The window thread: it answers each load by the address, and everything else at once.
    struct Screen {
        closed: Arc<Mutex<u32>>,
        /// How often the thread has answered all there was.
        rounds: Arc<AtomicU64>,
        ending: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Screen {
        fn on(views: Views) -> Self {
            let (closed, ending) = (Arc::new(Mutex::new(0)), Arc::new(AtomicBool::new(false)));
            let (count, end) = (Arc::clone(&closed), Arc::clone(&ending));
            let rounds = Arc::new(AtomicU64::new(0));
            let round = Arc::clone(&rounds);
            let thread = std::thread::spawn(move || {
                while !end.load(Ordering::SeqCst) {
                    for command in views.take_commands() {
                        match command {
                            Command::Close(_) => *count.lock().expect("count") += 1,
                            Command::Ask(id, n, what) => {
                                let mut page = Page::default();
                                let result = match what {
                                    Do::Load(url) if url.contains("never") => continue,
                                    Do::Load(url) if url.contains("x-pressed") => {
                                        views.push(id, Event::Closed);
                                        continue;
                                    }
                                    Do::Load(url) if url.contains("gone") => {
                                        Err("no such host".to_owned())
                                    }
                                    Do::Load(url) => {
                                        page.url = url;
                                        Ok(Value::Null)
                                    }
                                    _ => Ok(Value::Null),
                                };
                                let said = Said::Done(Done { n, result, page });
                                views.push(id, Event::Message(said.into_message()));
                            }
                            _ => {}
                        }
                    }
                    round.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            Self {
                closed,
                rounds,
                ending,
                thread: Some(thread),
            }
        }

        fn closed(&self) -> u32 {
            // The window thread takes it a moment later: the round after the one that may be on now has seen it.
            let now = self.rounds.load(Ordering::SeqCst);
            while self.rounds.load(Ordering::SeqCst) < now + 2 {
                std::thread::sleep(Duration::from_millis(1));
            }
            *self.closed.lock().expect("count")
        }
    }

    impl Drop for Screen {
        fn drop(&mut self) {
            self.ending.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn start() -> (Browser<Engine>, Engine, Screen) {
        let (engine, views) = (Engine::default(), Views::default());
        let browser = Browser {
            engine: engine.clone(),
            not_yet: None,
            ctx: egui::Context::default(),
            views: Some(views.clone()),
            window: AgentWindow {
                engine_port: 1,
                store: "/nowhere".into(),
            },
            live: None,
            shot_width: None,
            shots: 0,
            opened: false,
            told: Page::default(),
            untold: None,
        };
        (browser, engine, Screen::on(views))
    }

    fn open(id: &str, url: &str) -> Value {
        json!({ "id": id, "op": "open", "url": url })
    }

    /// With a page open, as the engine has it too.
    fn with_a_page() -> (Browser<Engine>, Engine, Screen) {
        let (mut browser, engine, screen) = start();
        engine.with(|b| b.queue.push(open("first", "https://example.com/")));
        browser.tick();
        assert_eq!(engine.result("first")["ok"], true);
        engine.with(|b| b.active = true);
        (browser, engine, screen)
    }

    #[test]
    fn a_press_in_the_chat_closes_the_window_while_a_page_loads() {
        let (mut browser, engine, screen) = with_a_page();
        engine.with(|b| b.queue.push(open("slow", "https://never.example/")));
        let ctx = browser.ctx.clone();
        let press = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            ask_to_close(&ctx);
        });
        let began = Instant::now();
        browser.tick();
        press.join().expect("pressed");
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(engine.result("slow")["error"], ENDED);
        assert_eq!(engine.ends(), [json!(false)], "not the user's X");
        assert_eq!(screen.closed(), 1);
        // The press was for that window and not for the next.
        engine.with(|b| b.queue.push(open("next", "https://example.com/")));
        browser.tick();
        browser.look();
        assert!(browser.live.is_some());
    }

    #[test]
    fn a_window_the_engine_counts_as_closed_goes() {
        let (mut browser, engine, screen) = with_a_page();
        browser.tick();
        assert_eq!(screen.closed(), 0, "both say open");
        // It waited too long for a close, dropped it, and will never send another.
        engine.with(|b| b.active = false);
        browser.tick();
        assert_eq!(screen.closed(), 1);
        assert!(browser.live.is_none());
    }

    #[test]
    fn the_users_x_ends_the_waiting_call_and_is_told_as_such() {
        let (mut browser, engine, _screen) = with_a_page();
        engine.with(|b| {
            b.queue.push(open("load", "https://x-pressed.example/"));
            b.queue
                .push(json!({ "id": "click", "op": "click", "x": 1, "y": 1 }));
        });
        browser.tick();
        assert_eq!(engine.result("load")["error"], CLOSED);
        assert_eq!(engine.result("click")["error"], CLOSED);
        assert_eq!(engine.ends(), [json!(true)]);
    }

    #[test]
    fn the_window_ends_at_once_while_the_engine_takes_its_time() {
        for by_user in [true, false] {
            let (mut browser, engine, screen) = with_a_page();
            engine.with(|b| {
                b.stalled = true;
                b.queue.push(open("again", "https://example.com/"));
            });
            let views = browser.views.clone().expect("views");
            let id = browser.live.as_ref().expect("open").view.id();
            let ctx = browser.ctx.clone();
            let seen = std::thread::scope(|s| {
                let user = s.spawn(|| {
                    if by_user {
                        views.push(id, Event::Closed);
                    } else {
                        ask_to_close(&ctx);
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    let seen = (screen.closed(), engine.ends().len());
                    engine.with(|b| b.stalled = false);
                    seen
                });
                browser.tick();
                user.join().expect("the user")
            });
            assert_eq!(seen, (1, 0), "gone, and nothing asked of a silent engine");
            assert_eq!(engine.ends(), [json!(by_user)]);
            let why = if by_user { CLOSED } else { ENDED };
            assert_eq!(engine.result("again")["error"], why);
            assert!(
                browser.live.is_none(),
                "the old command opens no new window"
            );
            // The agent may open it again.
            engine.with(|b| b.queue.push(open("later", "https://example.com/")));
            browser.tick();
            assert_eq!(engine.result("later")["ok"], true);
        }
    }

    #[test]
    fn a_first_page_that_does_not_open_leaves_no_window() {
        let (mut browser, engine, screen) = start();
        engine.with(|b| b.queue.push(open("a", "https://gone.example/")));
        browser.tick();
        let error = engine.result("a")["error"].clone();
        assert_eq!(error, "could not load https://gone.example/: no such host");
        assert_eq!(screen.closed(), 1);
        // One that fails later leaves the page that is there.
        let (mut browser, engine, screen) = with_a_page();
        engine.with(|b| b.queue.push(open("b", "https://gone.example/")));
        browser.tick();
        assert_eq!(
            (engine.result("b")["ok"].clone(), screen.closed()),
            (json!(false), 0)
        );
    }

    #[test]
    fn an_engine_that_is_gone_takes_the_window_along_and_hears_nothing() {
        let (mut browser, engine, screen) = with_a_page();
        let calls = engine.with(|b| {
            b.down = true;
            b.calls
        });
        browser.tick();
        browser.tick();
        assert_eq!(screen.closed(), 1);
        assert_eq!(
            engine.with(|b| b.calls),
            calls,
            "its port may be another program's"
        );
    }

    #[test]
    fn commands_run_in_their_order_and_a_close_is_no_kill_switch() {
        let (mut browser, engine, screen) = with_a_page();
        engine.with(|b| {
            b.queue = vec![
                json!({ "id": "1", "op": "scroll" }),
                json!({ "id": "2", "op": "close" }),
                json!({ "id": "3", "op": "capture" }),
                open("4", "file:///etc/passwd"),
                json!({ "op": "capture" }),
            ];
        });
        browser.tick();
        let answered: Vec<Value> = engine.with(|b| {
            let results = b.posts.iter().filter(|(p, _)| p.ends_with("/result"));
            results.map(|(_, v)| v["id"].clone()).collect()
        });
        assert_eq!(answered, ["first", "1", "2", "3", "4"]);
        assert_eq!(engine.result("2")["ok"], true);
        assert_eq!(engine.ends(), [json!(false)]);
        assert_eq!(
            engine.result("4")["error"],
            "only http(s) URLs can be opened"
        );
        assert_eq!(screen.closed(), 1);
    }

    #[test]
    fn a_system_nobody_tried_refuses_until_a_tester_switches_it_on() {
        assert_eq!(not_yet("linux", None), None);
        for os in ["windows", "macos"] {
            assert!(
                not_yet(os, None).is_some_and(|why| why.contains("not available")),
                "{os}"
            );
            assert!(not_yet(os, Some("0")).is_some(), "{os}");
            assert_eq!(not_yet(os, Some("1")), None, "{os}");
        }
        let (mut browser, engine, screen) = start();
        browser.not_yet = not_yet("windows", None);
        engine.with(|b| b.queue.push(open("a", "https://example.com/")));
        browser.tick();
        assert_eq!(
            engine.result("a")["error"],
            "the agent's browser is not available on Windows yet"
        );
        assert_eq!(
            (browser.live.is_none(), screen.closed()),
            (true, 0),
            "no window was made"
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
        live.ask(Do::Load(url.to_owned()), limit("open"))
            .expect("loads");
        let mut shot = None;
        let mut step = |live: &mut Live, command: &Value| {
            Hands {
                window: live,
                shot_width: &mut shot,
                until: Instant::now() + limit("act"),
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
        live.ask(Do::Script(cover.to_owned()), limit("act"))
            .expect("covered");
        let covered = step(&mut live, &act(&page, &gone));
        assert_eq!(covered, Err(stale("target changed or is covered")));
        let _ = std::fs::remove_dir_all(store);
    }
}
