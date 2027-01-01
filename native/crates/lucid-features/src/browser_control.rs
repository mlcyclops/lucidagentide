// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/browser_control.ts` (P-BROWSER.1): the agent-browser command queue and status store,
//! the mailbox between the `/api/browser` routes, which queue a command and wait for it, and the process
//! that drives the window, which drains the queue and posts results back. Closing the window is a kill
//! switch: [`BrowserControl::fail_all`] settles every waiter, so no route or tool call is left hanging.
//!
//! TS keeps this in module globals; here it is one [`BrowserControl`] shared behind an `Arc`.

use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::browser_snapshot::{BrowserAction, BrowserFreshness, BrowserPage};
use crate::js::number;

/// A settled result nobody has claimed is dropped after this long (ms).
pub const PENDING_TTL_MS: u32 = 120_000;

/// What a command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BrowserOp {
    /// Open an address.
    Open,
    /// Take a picture.
    Capture,
    /// Scroll.
    Scroll,
    /// Close the window.
    Close,
    /// Click a point.
    Click,
    /// Type text.
    Type,
    /// Drag between two points.
    Drag,
    /// Press a key combination.
    Keys,
    /// Observe the page.
    Snapshot,
    /// Carry out a chosen action.
    Act,
}

/// The mouse button of a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "a mouse click is left or right")]
pub enum BrowserButton {
    /// The default.
    Left,
    /// The context button.
    Right,
}

#[expect(
    clippy::ref_option,
    reason = "serde `serialize_with` passes a reference to the field"
)]
fn optional_number<S: serde::Serializer>(
    x: &Option<f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match x {
        Some(x) => number(x, serializer),
        None => serializer.serialize_none(),
    }
}

/// One queued instruction for the window. Points are pixels of the picture the agent last saw; the window
/// side maps them back. `Debug` prints no address, text or key combination.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCommand {
    /// The mailbox it is answered in.
    pub id: String,
    /// What to do.
    pub op: BrowserOp,
    /// `open`: the address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `scroll`: pixels.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_number"
    )]
    pub dy: Option<f64>,
    /// `click`, `drag`: start x.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_number"
    )]
    pub x: Option<f64>,
    /// `click`, `drag`: start y.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_number"
    )]
    pub y: Option<f64>,
    /// `drag`: end x.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_number"
    )]
    pub to_x: Option<f64>,
    /// `drag`: end y.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_number"
    )]
    pub to_y: Option<f64>,
    /// `click`: the button; absent is left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<BrowserButton>,
    /// `type` and `act` fills: the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `type`: press Enter after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press_enter: Option<bool>,
    /// `keys`: the combination asked for; the window side parses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
    /// `act`: the chosen candidate; the window side validates it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<BrowserAction>,
    /// `act`: what the page must still look like.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fresh: Option<BrowserFreshness>,
}

impl BrowserCommand {
    /// A command with no parameters.
    pub fn new(id: impl Into<String>, op: BrowserOp) -> Self {
        Self {
            id: id.into(),
            op,
            url: None,
            dy: None,
            x: None,
            y: None,
            to_x: None,
            to_y: None,
            button: None,
            text: None,
            press_enter: None,
            keys: None,
            action: None,
            fresh: None,
        }
    }
}

impl fmt::Debug for BrowserCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserCommand")
            .field("id", &self.id)
            .field("op", &self.op)
            .finish_non_exhaustive()
    }
}

/// The window's report on one command. `Debug` prints no message, picture, address or page.
#[derive(Clone, Default, PartialEq, Serialize)]
pub struct BrowserCommandResult {
    /// It worked.
    pub ok: bool,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `capture`: a `data:image/png;base64` URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png: Option<String>,
    /// The page title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The page address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `snapshot`: the observation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<BrowserPage>,
    /// `act`: a freshness or target check failed and nothing was done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
}

impl BrowserCommandResult {
    fn failed(error: &str) -> Self {
        Self {
            ok: false,
            error: Some(error.to_owned()),
            ..Self::default()
        }
    }
}

impl fmt::Debug for BrowserCommandResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserCommandResult")
            .field("ok", &self.ok)
            .field("stale", &self.stale)
            .finish_non_exhaustive()
    }
}

/// The live session, as the status route reports it. `Debug` prints no title or address.
#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStatus {
    /// A window is open.
    pub active: bool,
    /// Its title.
    pub title: String,
    /// Its address.
    pub url: String,
    /// When it opened, epoch ms.
    #[serde(serialize_with = "optional_number")]
    pub started_at: Option<f64>,
    /// Pictures taken.
    pub shots: u64,
}

impl fmt::Debug for BrowserStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserStatus")
            .field("active", &self.active)
            .field("shots", &self.shots)
            .finish_non_exhaustive()
    }
}

/// The fields of a status to change. `Debug` prints no title or address.
#[derive(Clone, Default, PartialEq)]
pub struct BrowserStatusPatch {
    /// [`BrowserStatus::active`].
    pub active: Option<bool>,
    /// [`BrowserStatus::title`].
    pub title: Option<String>,
    /// [`BrowserStatus::url`].
    pub url: Option<String>,
    /// [`BrowserStatus::started_at`]; `Some(None)` clears it.
    pub started_at: Option<Option<f64>>,
    /// [`BrowserStatus::shots`].
    pub shots: Option<u64>,
}

impl fmt::Debug for BrowserStatusPatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserStatusPatch")
            .field("active", &self.active)
            .field("shots", &self.shots)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Entry {
    result: Option<BrowserCommandResult>,
    waiters: Vec<(u64, Sender<BrowserCommandResult>)>,
    at: f64,
}

#[derive(Default)]
struct State {
    queue: Vec<BrowserCommand>,
    pending: HashMap<String, Entry>,
    status: BrowserStatus,
    latest_shot: Option<String>,
    activity_at: f64,
    next_waiter: u64,
}

impl State {
    fn settle(&mut self, id: &str, result: BrowserCommandResult, now: f64) {
        let entry = self.pending.entry(id.to_owned()).or_default();
        entry.at = now;
        if entry.waiters.is_empty() {
            // Parked for a late waiter.
            entry.result = Some(result);
        } else {
            for (_, waiter) in entry.waiters.drain(..) {
                // A waiter removes itself before it goes away, so this cannot fail.
                let _ = waiter.send(result.clone());
            }
            self.pending.remove(id);
        }
        self.activity_at = now;
    }
}

/// The mailbox. See the module docs.
pub struct BrowserControl {
    state: Mutex<State>,
    now: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl fmt::Debug for BrowserControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        f.debug_struct("BrowserControl")
            .field("queued", &state.queue.len())
            .field("pending", &state.pending.len())
            .finish_non_exhaustive()
    }
}

/// TS `Date.now()`.
fn epoch_ms() -> f64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (since.as_secs_f64() * 1000.0).floor()
}

impl Default for BrowserControl {
    fn default() -> Self {
        Self::with_clock(Box::new(epoch_ms))
    }
}

impl BrowserControl {
    /// An empty mailbox on `now`, epoch ms.
    pub fn with_clock(now: Box<dyn Fn() -> f64 + Send + Sync>) -> Self {
        Self {
            state: Mutex::default(),
            now,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every write leaves the state whole, so a panic elsewhere does not make it wrong.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues a command and opens its mailbox.
    pub fn enqueue(&self, command: BrowserCommand) {
        let now = (self.now)();
        let mut state = self.lock();
        state
            .pending
            .retain(|_, e| !e.waiters.is_empty() || now - e.at <= f64::from(PENDING_TTL_MS));
        state
            .pending
            .entry(command.id.clone())
            .or_insert_with(|| Entry {
                at: now,
                ..Entry::default()
            });
        state.queue.push(command);
        state.activity_at = now;
    }

    /// The queued commands, in order; the queue is left empty.
    pub fn drain(&self) -> Vec<BrowserCommand> {
        std::mem::take(&mut self.lock().queue)
    }

    /// Settles a command: every waiter gets the result, or it waits for a late one.
    pub fn complete(&self, id: &str, result: BrowserCommandResult) {
        let now = (self.now)();
        self.lock().settle(id, result, now);
    }

    /// Registers for a command's result at once; [`BrowserWaiter::wait`] blocks for it.
    pub fn wait_result(&self, id: &str) -> BrowserWaiter<'_> {
        let (sender, receiver) = channel();
        let now = (self.now)();
        let mut state = self.lock();
        let token = state.next_waiter;
        state.next_waiter += 1;
        let entry = state.pending.entry(id.to_owned()).or_insert_with(|| Entry {
            at: now,
            ..Entry::default()
        });
        if let Some(result) = entry.result.take() {
            // Already settled: hand it over and close the mailbox. The receiver is alive right here.
            let _ = sender.send(result);
            state.pending.remove(id);
        } else {
            entry.waiters.push((token, sender));
        }
        BrowserWaiter {
            control: self,
            id: id.to_owned(),
            token,
            receiver,
        }
    }

    /// The kill switch: drops everything queued and settles every waiter with `error`. A `close` stays queued: a
    /// window that was too busy to take it must still get it.
    pub fn fail_all(&self, error: &str) {
        let now = (self.now)();
        let mut state = self.lock();
        state.queue.retain(|command| command.op == BrowserOp::Close);
        let ids: Vec<String> = state.pending.keys().cloned().collect();
        for id in ids {
            state.settle(&id, BrowserCommandResult::failed(error), now);
        }
        state.pending.clear();
        state.activity_at = now;
    }

    /// Merges a partial update into the status.
    pub fn set_status(&self, patch: BrowserStatusPatch) {
        let now = (self.now)();
        let mut state = self.lock();
        let status = &mut state.status;
        if let Some(active) = patch.active {
            status.active = active;
        }
        if let Some(title) = patch.title {
            status.title = title;
        }
        if let Some(url) = patch.url {
            status.url = url;
        }
        if let Some(started_at) = patch.started_at {
            status.started_at = started_at;
        }
        if let Some(shots) = patch.shots {
            status.shots = shots;
        }
        state.activity_at = now;
    }

    /// A copy of the status.
    pub fn status(&self) -> BrowserStatus {
        self.lock().status.clone()
    }

    /// Keeps the newest picture.
    pub fn set_latest_shot(&self, png: Option<String>) {
        let now = (self.now)();
        let mut state = self.lock();
        state.latest_shot = png;
        state.activity_at = now;
    }

    /// The newest picture.
    pub fn latest_shot(&self) -> Option<String> {
        self.lock().latest_shot.clone()
    }

    /// When the browser last did anything, epoch ms; 0 before it has.
    pub fn last_activity_at(&self) -> f64 {
        self.lock().activity_at
    }
}

/// One registration for a command's result. Dropping it unregisters.
pub struct BrowserWaiter<'a> {
    control: &'a BrowserControl,
    id: String,
    token: u64,
    receiver: Receiver<BrowserCommandResult>,
}

impl fmt::Debug for BrowserWaiter<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserWaiter")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl BrowserWaiter<'_> {
    fn unregister(&self) {
        let mut state = self.control.lock();
        let Some(entry) = state.pending.get_mut(&self.id) else {
            return;
        };
        let before = entry.waiters.len();
        entry.waiters.retain(|(token, _)| *token != self.token);
        if before != entry.waiters.len() && entry.waiters.is_empty() && entry.result.is_none() {
            state.pending.remove(&self.id);
        }
    }

    /// The result, or a failed one saying it timed out after `timeout`. It never waits longer.
    pub fn wait(self, timeout: Duration) -> BrowserCommandResult {
        self.receiver
            .recv_timeout(timeout)
            .ok()
            .or_else(|| {
                // Results are sent under the lock: once unregistered, none can still be on its way.
                self.unregister();
                self.receiver.try_recv().ok()
            })
            .unwrap_or_else(|| {
                // A command the window has not taken is dropped, or a retry would run it twice. A close is wanted
                // however late.
                let mut state = self.control.lock();
                state
                    .queue
                    .retain(|command| command.id != self.id || command.op == BrowserOp::Close);
                BrowserCommandResult::failed("timed out waiting for the browser window")
            })
    }
}

impl Drop for BrowserWaiter<'_> {
    fn drop(&mut self) {
        self.unregister();
    }
}
