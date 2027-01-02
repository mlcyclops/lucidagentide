// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/browser/*`: the mailbox between the agent's `browser_*` tools and the process that drives the window
//! (`desktop/dev.ts` over `desktop/browser_control.ts`). A tool queues a command and waits; the window takes the
//! queue and posts what came of it. Which addresses the window loads, redirects included, the window decides
//! (`lucid_webview::agent::Gate`), after omp asked the user for the `browser_open`.
//!
//! The list of processes is the TypeScript engine's, so it is told each change of the window's state.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use hyper::header::HeaderMap;
use lucid_features::browser_control::{
    BrowserButton, BrowserCommand, BrowserCommandResult, BrowserControl, BrowserOp, BrowserStatus,
    BrowserStatusPatch,
};
use lucid_features::browser_snapshot::{
    BrowserAction, BrowserActionKind, BrowserFreshness, BrowserPage,
};
use lucid_relay_client::browser_keys::parse_key_combo;
use serde_json::{Value, json};

use crate::agent_sender::Senders;
use crate::local::{self, Asked, Local, Outcome};
use tokio::sync::watch;

/// The largest body of a tool's request. The largest the tools send is one fill of 2000 characters beside the page
/// marker it was decided on.
const TOOL_BODY_MAX: u64 = 2 * 1024 * 1024;
/// The longest text `type` and a fill take, in UTF-16 units.
const TEXT_MAX: usize = 2000;
/// The farthest one scroll goes.
const SCROLL_MAX: f64 = 20_000.0;

const CLOSED_BY_USER: &str = "browser closed by user";
const WINDOW_CLOSED: &str = "browser window closed";

/// How long a route waits for the window (`waitBrowserResult` in `desktop/dev.ts`).
#[derive(Debug, Clone, Copy)]
pub struct Holds {
    /// `open`.
    pub open: Duration,
    /// `type`, `drag`, `act`.
    pub long: Duration,
    /// Every other command.
    pub short: Duration,
}

impl Default for Holds {
    fn default() -> Self {
        Self {
            open: Duration::from_secs(20),
            long: Duration::from_secs(15),
            short: Duration::from_secs(10),
        }
    }
}

/// The group `browser`.
#[derive(Debug)]
pub struct Browser {
    control: BrowserControl,
    senders: Senders,
    holds: Holds,
    seq: AtomicU64,
    /// The user closed the window, so the next refusals say so.
    killed: AtomicBool,
    /// `open` commands that wait for the window: a close then has something to close.
    opening: AtomicUsize,
    /// The status for the TypeScript engine, which lists the processes.
    told: watch::Sender<BrowserStatus>,
}

fn failed(error: &str) -> Outcome {
    Outcome::json(&json!({ "ok": false, "error": error }))
}

/// `{ ok: true, data }`, without a copy of `data`, which holds whole pictures.
fn done(data: Value) -> Outcome {
    let answer = [
        ("ok".to_owned(), Value::Bool(true)),
        ("data".to_owned(), data),
    ];
    Outcome::json(&Value::Object(answer.into_iter().collect()))
}

/// Why a command did not happen.
fn why(result: BrowserCommandResult, otherwise: &str) -> String {
    result.error.unwrap_or_else(|| otherwise.to_owned())
}

/// `Number(value)` of a field of a body; what is no number is `NaN`.
fn to_number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(s)) if s.trim().is_empty() => 0.0,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// A coordinate of the last picture.
fn point(value: Option<&Value>) -> Option<f64> {
    let x = to_number(value);
    (x.is_finite() && x >= 0.0).then_some(x)
}

/// A title or address the window sent, when it says something.
fn said(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty())
}

fn is_web(url: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

impl Browser {
    /// An empty mailbox: no window is open.
    #[must_use]
    pub fn new(senders: Senders, holds: Holds) -> Self {
        let told = senders.status_teller();
        Self {
            told,
            control: BrowserControl::default(),
            senders,
            holds,
            seq: AtomicU64::new(0),
            killed: AtomicBool::new(false),
            opening: AtomicUsize::new(0),
        }
    }

    /// The next command, with its id.
    fn command(&self, op: BrowserOp) -> BrowserCommand {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        BrowserCommand::new(format!("bcmd_{seq}"), op)
    }

    /// Queues `command` and waits for what the window says of it.
    fn run(&self, command: BrowserCommand, hold: Duration) -> BrowserCommandResult {
        let id = command.id.clone();
        self.control.enqueue(command);
        self.control.wait_result(&id).wait(hold)
    }

    /// The refusal of a command while no window is open.
    fn no_window(&self) -> Option<Outcome> {
        if self.control.status().active {
            return None;
        }
        Some(failed(if self.killed.load(Ordering::SeqCst) {
            CLOSED_BY_USER
        } else {
            "no browser window is open - call browser_open first"
        }))
    }

    /// Changes the status, and has the engine that lists the processes told.
    fn set_status(&self, patch: BrowserStatusPatch) {
        self.control.set_status(patch);
        // Read under the sender's lock, so a later change is never replaced by an earlier one.
        self.told.send_modify(|told| *told = self.control.status());
    }

    fn page_now(&self, title: Option<String>, url: Option<String>) {
        let (title, url) = (said(title), said(url));
        if title.is_some() || url.is_some() {
            self.set_status(BrowserStatusPatch {
                title,
                url,
                ..BrowserStatusPatch::default()
            });
        }
    }

    fn open(&self, body: &Value) -> Outcome {
        // Only a string: an array of one address is `String`ed into it by the TypeScript engine.
        let target = body["url"].as_str().unwrap_or_default().trim();
        if !is_web(target) {
            return failed("browser_open needs an http:// or https:// URL");
        }
        let mut command = self.command(BrowserOp::Open);
        command.url = Some(target.to_owned());
        self.opening.fetch_add(1, Ordering::SeqCst);
        let result = self.run(command, self.holds.open);
        self.opening.fetch_sub(1, Ordering::SeqCst);
        if !result.ok {
            return failed(&why(result, "the browser window did not respond"));
        }
        self.killed.store(false, Ordering::SeqCst);
        let was_active = self.control.status().active;
        let (title, url) = (
            result.title,
            result.url.unwrap_or_else(|| target.to_owned()),
        );
        self.set_status(BrowserStatusPatch {
            active: Some(true),
            title: Some(title.clone().unwrap_or_else(|| target.to_owned())),
            url: Some(url.clone()),
            started_at: (!was_active).then(|| Some(now_ms())),
            shots: (!was_active).then_some(0),
        });
        done(json!({ "title": title.unwrap_or_default(), "url": url }))
    }

    fn capture(&self) -> Outcome {
        if let Some(refused) = self.no_window() {
            return refused;
        }
        let result = self.run(self.command(BrowserOp::Capture), self.holds.short);
        let Some(png) = result.png.clone().filter(|_| result.ok) else {
            return failed(&why(result, "capture failed"));
        };
        self.control.set_latest_shot(Some(png.clone()));
        let title = said(result.title);
        self.set_status(BrowserStatusPatch {
            shots: Some(self.control.status().shots + 1),
            title: title.clone(),
            url: said(result.url),
            ..BrowserStatusPatch::default()
        });
        done(json!({ "png": png, "title": title.unwrap_or_default() }))
    }

    fn scroll(&self, body: &Value) -> Outcome {
        let dy = to_number(body.get("dy"));
        let dy = if dy.is_finite() {
            dy.clamp(-SCROLL_MAX, SCROLL_MAX)
        } else {
            800.0
        };
        let mut command = self.command(BrowserOp::Scroll);
        command.dy = Some(dy);
        let result = self.run(command, self.holds.short);
        if !result.ok {
            return failed(&why(result, "scroll failed"));
        }
        done(json!({ "dy": local::number(dy), "title": result.title.unwrap_or_default() }))
    }

    fn click(&self, body: &Value) -> Outcome {
        let (Some(x), Some(y)) = (point(body.get("x")), point(body.get("y"))) else {
            return failed(
                "browser_click needs finite x and y snapshot coordinates (0 or greater)",
            );
        };
        let (button, name) = if body["button"] == "right" {
            (BrowserButton::Right, "right")
        } else {
            (BrowserButton::Left, "left")
        };
        let mut command = self.command(BrowserOp::Click);
        (command.x, command.y, command.button) = (Some(x), Some(y), Some(button));
        let result = self.run(command, self.holds.short);
        if !result.ok {
            return failed(&why(result, "click failed"));
        }
        done(json!({
            "button": name,
            "title": result.title.unwrap_or_default(),
            "url": result.url.unwrap_or_default(),
        }))
    }

    fn type_text(&self, body: &Value) -> Outcome {
        let text = local::js_string(body.get("text"));
        let length = text.encode_utf16().count();
        if length == 0 || length > TEXT_MAX {
            return failed("browser_type needs text of 1 to 2000 characters");
        }
        let mut command = self.command(BrowserOp::Type);
        command.text = Some(text);
        command.press_enter = Some(body["pressEnter"] == true);
        let result = self.run(command, self.holds.long);
        if !result.ok {
            return failed(&why(result, "type failed"));
        }
        done(json!({ "typed": length, "title": result.title.unwrap_or_default() }))
    }

    fn drag(&self, body: &Value) -> Outcome {
        let [Some(x), Some(y), Some(to_x), Some(to_y)] =
            ["x", "y", "toX", "toY"].map(|name| point(body.get(name)))
        else {
            return failed(
                "browser_drag needs finite x, y, toX and toY snapshot coordinates (0 or greater)",
            );
        };
        let mut command = self.command(BrowserOp::Drag);
        (command.x, command.y) = (Some(x), Some(y));
        (command.to_x, command.to_y) = (Some(to_x), Some(to_y));
        let result = self.run(command, self.holds.long);
        if !result.ok {
            return failed(&why(result, "drag failed"));
        }
        done(json!({
            "title": result.title.unwrap_or_default(),
            "url": result.url.unwrap_or_default(),
        }))
    }

    fn keys(&self, body: &Value) -> Outcome {
        let keys = local::js_string(body.get("keys"));
        if let Err(wrong) = parse_key_combo(&keys) {
            return failed(&format!("browser_keys: {wrong}"));
        }
        let mut command = self.command(BrowserOp::Keys);
        command.keys = Some(keys.clone());
        let result = self.run(command, self.holds.short);
        if !result.ok {
            return failed(&why(result, "key press failed"));
        }
        done(json!({
            "keys": keys,
            "title": result.title.unwrap_or_default(),
            "url": result.url.unwrap_or_default(),
        }))
    }

    fn snapshot(&self) -> Outcome {
        let result = self.run(self.command(BrowserOp::Snapshot), self.holds.short);
        let Some(page) = result.page.clone().filter(|_| result.ok) else {
            return failed(&why(result, "snapshot failed"));
        };
        self.page_now(result.title, result.url);
        done(json!({ "page": page }))
    }

    fn act(&self, body: &Value) -> Outcome {
        let Some(action) = BrowserAction::from_value(&body["action"]) else {
            return failed(
                "browser_act needs a snapshot action (id, kind, label, and node/delta for its kind)",
            );
        };
        let Some(fresh) = BrowserFreshness::from_value(&body["fresh"]) else {
            return failed(
                "browser_act needs the freshness reference of the snapshot the decision was made against",
            );
        };
        let text = body.get("text").map(|text| match text {
            Value::Null => "null".to_owned(),
            other => local::js_string(Some(other)),
        });
        if action.kind == BrowserActionKind::Fill {
            let length = text.as_ref().map_or(0, |t| t.encode_utf16().count());
            if length == 0 || length > TEXT_MAX {
                return failed("browser_act fill needs text of 1 to 2000 characters");
            }
        } else if text.is_some() {
            return failed("browser_act only accepts text for a fill action");
        }
        let mut command = self.command(BrowserOp::Act);
        (command.action, command.fresh, command.text) = (Some(action), Some(fresh), text);
        let result = self.run(command, self.holds.long);
        if !result.ok {
            let stale = result.stale == Some(true);
            let error = why(result, "act failed");
            return Outcome::json(&if stale {
                json!({ "ok": false, "error": error, "stale": true })
            } else {
                json!({ "ok": false, "error": error })
            });
        }
        done(json!({
            "title": result.title.unwrap_or_default(),
            "url": result.url.unwrap_or_default(),
        }))
    }

    /// Closing an already closed window is fine. The command stays queued until the window takes it, also when this
    /// route no longer waits for it: a window that was busy is closed all the same.
    fn close(&self) -> Outcome {
        if self.control.status().active || self.opening.load(Ordering::SeqCst) > 0 {
            self.run(self.command(BrowserOp::Close), self.holds.short);
            self.set_status(BrowserStatusPatch {
                active: Some(false),
                ..BrowserStatusPatch::default()
            });
            self.control.fail_all(WINDOW_CLOSED);
        }
        done(json!({ "closed": true }))
    }

    fn shot(&self) -> Outcome {
        self.control
            .latest_shot()
            .map_or_else(|| failed("no shot yet"), |png| done(json!({ "png": png })))
    }

    /// The window's word: it moved on, or it ended.
    fn window_says(&self, body: &Value) -> Outcome {
        let inactive = BrowserStatusPatch {
            active: Some(false),
            ..BrowserStatusPatch::default()
        };
        if body["closedByUser"] == true {
            self.killed.store(true, Ordering::SeqCst);
            self.set_status(inactive);
            self.control.fail_all(CLOSED_BY_USER);
        } else if body["active"] == false {
            // A window that was not counted as open has no commands to fail, but for an `open` that waits for the
            // next one.
            let was_active = self.control.status().active;
            self.set_status(inactive);
            if was_active {
                self.control.fail_all(WINDOW_CLOSED);
            }
        } else if self.control.status().active {
            let text = |name: &str| body[name].as_str().map(str::to_owned);
            self.set_status(BrowserStatusPatch {
                title: text("title"),
                url: text("url"),
                ..BrowserStatusPatch::default()
            });
        }
        done(json!(self.control.status()))
    }

    fn result(&self, body: &Value) -> Outcome {
        let id = body["id"].as_str().filter(|id| !id.is_empty());
        if let Some(id) = id {
            let text = |name: &str| body[name].as_str().map(str::to_owned);
            self.control.complete(
                id,
                BrowserCommandResult {
                    ok: body["ok"] == true,
                    error: text("error"),
                    png: text("png").filter(|png| png.starts_with("data:image/")),
                    title: text("title"),
                    url: text("url"),
                    page: BrowserPage::from_value(&body["page"]),
                    stale: body["stale"].as_bool(),
                },
            );
        }
        done(json!({ "settled": id.is_some() }))
    }

    /// Whether the agent's tools call this route.
    fn for_tools(path: &str) -> bool {
        matches!(
            path,
            "/api/browser/open"
                | "/api/browser/capture"
                | "/api/browser/scroll"
                | "/api/browser/click"
                | "/api/browser/type"
                | "/api/browser/drag"
                | "/api/browser/keys"
                | "/api/browser/snapshot"
                | "/api/browser/act"
                | "/api/browser/close"
                | "/api/browser/shot"
        )
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| (since.as_secs_f64() * 1000.0).floor())
}

impl Local for Browser {
    fn group(&self) -> &'static str {
        "browser"
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        let reads = matches!(
            asked.path,
            "/api/browser/shot" | "/api/browser/status" | "/api/browser/commands"
        );
        reads || (asked.method == "POST" && asked.path.starts_with("/api/browser/"))
    }

    fn agent_route(&self, asked: &Asked<'_>) -> bool {
        Self::for_tools(asked.path) && self.takes(asked)
    }

    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        Self::for_tools(asked.path).then(|| {
            (
                TOOL_BODY_MAX,
                failed("the request is too large for a browser command"),
            )
        })
    }

    fn answer_agent(&self, asked: &Asked<'_>, sent: &HeaderMap, body: &[u8]) -> Outcome {
        self.senders
            .admit(asked, sent, body, || self.answer(asked, body))
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let json = || local::body_json(body);
        let answer = match (asked.method, asked.path) {
            (_, "/api/browser/shot") => Ok(self.shot()),
            ("POST", "/api/browser/status") => json().map(|b| self.window_says(&b)),
            (_, "/api/browser/status") => Ok(done(json!(self.control.status()))),
            (_, "/api/browser/commands") => Ok(done(json!({ "commands": self.control.drain() }))),
            (_, "/api/browser/result") => json().map(|b| self.result(&b)),
            (_, "/api/browser/open") => json().map(|b| self.open(&b)),
            (_, "/api/browser/capture") => Ok(self.capture()),
            (_, "/api/browser/close") => Ok(self.close()),
            (_, path) => match self.no_window() {
                Some(refused) => Ok(refused),
                None => match path {
                    "/api/browser/scroll" => json().map(|b| self.scroll(&b)),
                    "/api/browser/click" => json().map(|b| self.click(&b)),
                    "/api/browser/type" => json().map(|b| self.type_text(&b)),
                    "/api/browser/drag" => json().map(|b| self.drag(&b)),
                    "/api/browser/keys" => json().map(|b| self.keys(&b)),
                    "/api/browser/snapshot" => Ok(self.snapshot()),
                    "/api/browser/act" => json().map(|b| self.act(&b)),
                    _ => Ok(Outcome::error(hyper::StatusCode::NOT_FOUND, "not found")),
                },
            },
        };
        answer.unwrap_or_else(|failed| failed)
    }
}
