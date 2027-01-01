// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `share-guest`, the `/api/collab/join` side of `desktop/dev.ts`: one joined share at a time, on a thread of
//! its own, whose view goes to the window as NDJSON until the share ends. The relay of a link is checked against the
//! managed policy before anything is dialed.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hyper::StatusCode;
use lucid_relay_client::crypto::RoomKey;
use lucid_relay_client::frames::{HostFrame, Participant, Welcome};
use lucid_relay_client::guest::{CollabGuest, GuestHooks, GuestPhase, GuestStartOpts};
use lucid_relay_client::link::{ParsedShareLink, parse_share_link};
use lucid_relay_client::relay_client::{CollabSocket, CollabSocketOptions};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

use super::feed::{Lines, feed};
use super::{as_kind, configured_relay, display_name, managed_sections, serving_base, socket};
use crate::local::{Asked, Asker, Local, Outcome, body_json, js_string};
use crate::owners::OwnerTable;
use crate::settings_link::SettingsLink;

const GROUP: &str = "share-guest";
/// Between two looks at the clock and the owner.
const TICK: Duration = Duration::from_millis(250);
/// Silence after which the stream says that it is alive (`chat_stream.ts`).
const QUIET: Duration = Duration::from_secs(15);
/// For the thread of the share to answer.
const ANSWER: Duration = Duration::from_secs(10);

/// What the group asks of the thread of a share.
enum Ask {
    /// The socket has something.
    Wake,
    /// `true` when it was sent.
    Prompt(String, Vec<String>, SyncSender<bool>),
    Abort(SyncSender<bool>),
    Model(String, SyncSender<bool>),
    Workspace(String, SyncSender<bool>),
    Leave,
}

/// The group `share-guest`.
#[derive(Debug)]
pub struct ShareGuest {
    link: SettingsLink,
    owners: watch::Receiver<OwnerTable>,
    asker: Asker,
    /// The share last joined.
    current: Mutex<Option<Sender<Ask>>>,
}

impl ShareGuest {
    /// Nothing joined.
    #[must_use]
    pub fn new(link: SettingsLink, owners: watch::Receiver<OwnerTable>) -> Self {
        Self {
            link,
            owners,
            asker: Asker::default(),
            current: Mutex::default(),
        }
    }

    fn leave(&self) {
        let share = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(share) = share {
            let _ = share.send(Ask::Leave);
        }
    }

    /// What the thread of the joined share answers; `None` without one.
    fn asks(&self, ask: impl FnOnce(SyncSender<bool>) -> Ask) -> Option<bool> {
        let share = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let (answer, answered) = sync_channel(1);
        share.send(ask(answer)).ok()?;
        answered.recv_timeout(ANSWER).ok()
    }

    /// `{ ok: true, data: { sent: true } }`, or why not.
    fn sent(sent: Option<bool>, refused: &str) -> Outcome {
        match sent {
            Some(true) => Outcome::data(&json!({ "sent": true })),
            Some(false) => failed(refused),
            None => failed("you are not connected to a shared session"),
        }
    }

    fn join(&self, body: &Value) -> Outcome {
        // The room id goes into the address that is dialed: only what a room id is made of.
        let plain = |id: &str| {
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        let parsed = parse_share_link(&js_string(body.get("link")));
        let Some(link) = parsed.ok().filter(|link| plain(&link.room_id)) else {
            return failed("that invite link is malformed");
        };
        let values = match self.link.values() {
            Ok(values) => values,
            Err(e) => return Outcome::failed(&e),
        };
        let base = link.relay.clone().or_else(|| {
            serving_base(&self.asker).or_else(|| Some(configured_relay(&values)?.ws_base))
        });
        let Some(base) = base else {
            return failed(
                "this link carries no relay, and no relay is configured to fall back to",
            );
        };
        let address = format!("{}/r/{}", base.trim_end_matches('/'), link.room_id);
        let policy = RelayPolicy::from_config(&managed_sections());
        let url = match RelayUrl::authorize(&address, &policy) {
            Ok(url) => url,
            Err(why) => return failed(&why),
        };
        let (lines, feed) = feed();
        let (ask, asked) = channel();
        let share = Share {
            url,
            link,
            name: display_name(&values),
            lines,
            ask: ask.clone(),
            owners: self.owners.clone(),
            runtime: Handle::current(),
        };
        let thread = std::thread::Builder::new().name("share guest".to_owned());
        if let Err(e) = thread.spawn(move || share.run(&asked)) {
            return Outcome::failed(&e);
        }
        // One step, so that of two joins at once one ends and the one that goes on can be left.
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(before) = current.replace(ask) {
            let _ = before.send(Ask::Leave);
        }
        Outcome::Stream(feed)
    }
}

/// What the window reads while the link is dialed again. The socket's reason is named only when it says more than
/// that the connection is lost, and never with its close code.
fn redial_notice(reason: &str) -> String {
    let why = reason
        .rsplit_once(" (code ")
        .map_or(reason, |(why, _)| why)
        .trim();
    if why.is_empty() || why.starts_with("connection lost") {
        "Connection lost. Trying again.".to_owned()
    } else {
        format!("Connection lost ({why}). Trying again.")
    }
}

/// `{ ok: false, error }` of `json()`.
fn failed(error: &str) -> Outcome {
    Outcome::json(&json!({ "ok": false, "error": error }))
}

impl Local for ShareGuest {
    fn group(&self) -> &'static str {
        GROUP
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        // These two read no body.
        match asked.path {
            "/api/collab/leave" => {
                self.leave();
                return Outcome::data(&json!({ "left": true }));
            }
            "/api/collab/guest-abort" => {
                let _ = self.asks(Ask::Abort);
                return Outcome::data(&json!({ "aborted": true }));
            }
            _ => {}
        }
        let body = match body_json(body) {
            Ok(body) => body,
            Err(bad) => return bad,
        };
        match asked.path {
            "/api/collab/join" => self.join(&body),
            "/api/collab/guest-prompt" => {
                let images = body.get("images").and_then(Value::as_array);
                let images = images
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                let text = js_string(body.get("text"));
                Self::sent(
                    self.asks(|answer| Ask::Prompt(text, images, answer)),
                    "you are watching read-only - ask the host for an edit link",
                )
            }
            "/api/collab/guest-model" => {
                let value = js_string(body.get("value"));
                Self::sent(
                    self.asks(|answer| Ask::Model(value, answer)),
                    "you can't switch the model here - ask the host for an edit link",
                )
            }
            "/api/collab/guest-workspace" => {
                let id = js_string(body.get("id"));
                Self::sent(
                    self.asks(|answer| Ask::Workspace(id, answer)),
                    "you can't switch the folder here - ask the host for an edit link",
                )
            }
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}

/// One joined share, before its thread starts.
struct Share {
    url: RelayUrl,
    link: ParsedShareLink,
    name: String,
    lines: Lines,
    ask: Sender<Ask>,
    owners: watch::Receiver<OwnerTable>,
    runtime: Handle,
}

/// What the window is told, and when the last time was.
struct Window {
    lines: Lines,
    said: Cell<Instant>,
    over: Cell<bool>,
}

impl Window {
    fn emit(&self, event: &Value) {
        self.said.set(Instant::now());
        self.lines.emit(event);
    }
}

struct Hooks(Rc<Window>);

impl GuestHooks for Hooks {
    fn welcome(&self, welcome: &Welcome) {
        let keys = ["header", "transcript", "participants", "readOnly"];
        let frame = HostFrame::Welcome(Box::new(welcome.clone()));
        self.0.emit(&as_kind("welcome", frame, &keys));
    }

    fn event(&self, event: &Value, _seq: Option<u64>) {
        self.0.emit(&json!({ "kind": "event", "event": event }));
    }

    fn state(&self, participants: &[Participant], model: &str, context_pct: Option<f64>) {
        let keys = ["participants", "model", "contextPct"];
        let frame = HostFrame::State {
            participants: participants.to_vec(),
            model: model.to_owned(),
            context_pct,
            posture: None,
        };
        self.0.emit(&as_kind("state", frame, &keys));
    }

    fn error(&self, message: &str) {
        self.0.emit(&json!({ "kind": "error", "message": message }));
    }

    fn reconnecting(&self, reason: &str) {
        let message = redial_notice(reason);
        self.0
            .emit(&json!({ "kind": "notice", "message": message, "redialing": true }));
    }

    fn watching_only(&self, note: &str) {
        self.0
            .emit(&json!({ "kind": "notice", "message": note, "redialing": false }));
    }

    fn end(&self, reason: &str) {
        self.0.emit(&json!({ "kind": "end", "reason": reason }));
        self.0.over.set(true);
    }
}

impl Share {
    fn run(self, asked: &Receiver<Ask>) {
        let window = Rc::new(Window {
            lines: self.lines,
            said: Cell::new(Instant::now()),
            over: Cell::new(false),
        });
        let Ok(key) = RoomKey::import(&self.link.key) else {
            let message = "the invite link's key is invalid";
            window.emit(&json!({ "kind": "error", "message": message }));
            return;
        };
        let ask = Mutex::new(self.ask);
        let bell = socket::Bell::new(move || {
            let ask = ask.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = ask.send(Ask::Wake);
        });
        let sockets = socket::factory(self.runtime, Arc::clone(&bell));
        let socket = CollabSocket::new(CollabSocketOptions::new(self.url, key, sockets));
        let opts = GuestStartOpts {
            name: self.name,
            write_token: self.link.write_token,
        };
        let guest = CollabGuest::new(socket.clone(), opts, Rc::new(Hooks(Rc::clone(&window))));
        guest.start();
        // What the window asks for now. While there is no live session nothing is sent, and the answer is dropped, which
        // the route reads as not connected.
        let send = |answer: SyncSender<bool>, write: &dyn Fn() -> bool| {
            if guest.phase() == GuestPhase::Live {
                let _ = answer.send(write());
            }
        };
        let handle = |ask: Ask| match ask {
            Ask::Wake => {}
            Ask::Prompt(text, images, answer) => {
                send(answer, &|| guest.send_prompt(&text, &images, None, None));
            }
            Ask::Abort(answer) => send(answer, &|| guest.abort()),
            Ask::Model(value, answer) => send(answer, &|| guest.set_model(&value)),
            Ask::Workspace(id, answer) => send(answer, &|| guest.set_workspace(&id)),
            Ask::Leave => guest.leave("you left the session"),
        };
        while !window.over.get() {
            match asked.recv_timeout(TICK) {
                // All that waits is done before the socket is read again.
                Ok(ask) => std::iter::once(ask)
                    .chain(asked.try_iter())
                    .for_each(handle),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => guest.leave("you left the session"),
            }
            // The group went to the other engine, or the window closed its stream.
            if !self.owners.borrow().is_ours(GROUP) || window.lines.closed() {
                guest.leave("you left the session");
            }
            bell.answer();
            socket.pump();
            if window.said.get().elapsed() >= QUIET {
                window.emit(&json!({ "type": "ping" }));
            }
        }
        socket.close();
    }
}

#[cfg(test)]
mod tests {
    use super::redial_notice;

    #[test]
    fn a_redial_is_told_once_and_without_a_code() {
        for lost in [
            "connection lost (code 1006)",
            "connection lost, replacement closed before ready (code 1006)",
            "",
        ] {
            assert_eq!(
                redial_notice(lost),
                "Connection lost. Trying again.",
                "{lost}"
            );
        }
        assert_eq!(
            redial_notice("relay restarting"),
            "Connection lost (relay restarting). Trying again."
        );
    }
}
