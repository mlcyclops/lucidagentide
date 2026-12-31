// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The watch beside the window: the "Needs you" OS notifications (`startAttentionLoop`, `main.ts`)
//! and how many Fleet agents work, which the question before closing needs. It runs on its own
//! thread, so a minimized window hears of both, and it does not wake a window at rest.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use eframe::egui::{Context, ViewportCommand};
use lucid_shell::os::attention::{ATTENTION_POLL_MS, AttentionTracker, TickContext};
use lucid_shell::os::notifier::{Notifier, OnClick, SystemNotifier};
use lucid_ui::areas::{Engine as _, EngineCall};
use lucid_ui::engine::ApiEngine;
use serde_json::Value;

/// `AbortSignal.timeout(5000)`, `main.ts`.
const PATIENCE: Duration = Duration::from_secs(5);

/// What the watch and the window tell each other.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    /// The window has focus, as of its last frame.
    focused: AtomicBool,
    working: AtomicUsize,
    /// The agent of a notification the user clicked.
    clicked: Mutex<Option<String>>,
}

impl Watch {
    /// Notes what the window knows; call it each frame.
    pub(crate) fn see(&self, ctx: &Context) {
        let focused = ctx.input(|i| i.viewport().focused) == Some(true);
        self.focused.store(focused, Ordering::Relaxed);
    }

    /// Fleet agents at work, as last read.
    pub(crate) fn working(&self) -> usize {
        self.working.load(Ordering::Relaxed)
    }

    /// The agent to open, once.
    pub(crate) fn take_clicked(&self) -> Option<String> {
        self.clicked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// Brings the window up, also from the taskbar (`restore(); show(); focus()`).
pub(crate) fn raise(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Looks at the engine every [`ATTENTION_POLL_MS`] until `ending`.
pub(crate) fn run(
    watch: &Arc<Watch>,
    engine: &ApiEngine,
    window: &OnceLock<Context>,
    ending: &AtomicBool,
) {
    let notifier = SystemNotifier {
        app_name: "LUCID".to_owned(),
    };
    let mut tracker = AttentionTracker::default();
    while !ending.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(ATTENTION_POLL_MS));
        let Some(ctx) = window.get() else { continue };
        if !engine.is_running() {
            watch.working.store(0, Ordering::Relaxed);
            continue;
        }
        if let Some(n) = ask(engine, "/api/fleet/status").as_ref().and_then(working) {
            watch.working.store(n, Ordering::Relaxed);
        }
        if let Some(mut feed) = ask(engine, "/api/attention") {
            // `viewing` is the engine's promoted agent, which no view of this window shows:
            // holding its news back would drop it unseen.
            feed["viewing"] = Value::Null;
            notify(watch, &mut tracker, &notifier, &feed, ctx);
        }
    }
}

/// The `data` of the reply to a GET of `path` (`engineData`); `None` for anything else, late
/// answers included.
fn ask(engine: &ApiEngine, path: &str) -> Option<Value> {
    let (tx, rx) = mpsc::channel();
    engine.call_quiet(
        EngineCall::get(path),
        // Nobody listens once the wait is over.
        Box::new(move |r| drop(tx.send(r))),
    );
    data(&rx.recv_timeout(PATIENCE).ok()?.ok()?)
}

fn data(body: &str) -> Option<Value> {
    let mut reply: Value = serde_json::from_str(body).ok()?;
    (reply.get("ok") == Some(&Value::Bool(true))).then(|| reply["data"].take())
}

/// The agents of a `/api/fleet/status` reply whose turn runs or waits for an approval
/// (`laneStages`).
fn working(status: &Value) -> Option<usize> {
    let lanes = status.get("lanes")?.as_array()?;
    Some(
        lanes
            .iter()
            .filter(|l| matches!(l["status"].as_str(), Some("working" | "needs-approval")))
            .count(),
    )
}

/// Shows what one `/api/attention` reply has that is new. A click raises the window and names the
/// agent. A notification the system refuses is dropped: the bell still lists the item.
fn notify(
    watch: &Arc<Watch>,
    tracker: &mut AttentionTracker,
    notifier: &impl Notifier,
    feed: &Value,
    ctx: &Context,
) {
    let now = TickContext {
        focused: watch.focused.load(Ordering::Relaxed),
        supported: notifier.is_supported(),
    };
    for notice in tracker.tick(feed, now) {
        let (watch, ctx, lane) = (Arc::clone(watch), ctx.clone(), notice.lane_id.clone());
        let click: OnClick = Box::new(move || {
            *watch.clicked.lock().unwrap_or_else(PoisonError::into_inner) = Some(lane);
            raise(&ctx);
        });
        let _ = notifier.show(&notice, click);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;

    use eframe::egui::{RawInput, ViewportId};
    use lucid_shell::os::attention::AttentionNotice;
    use serde_json::json;

    use super::*;

    /// Keeps what it was given, click included.
    #[derive(Default)]
    struct Kept(RefCell<Vec<(AttentionNotice, OnClick)>>);

    impl Notifier for Kept {
        fn is_supported(&self) -> bool {
            true
        }
        fn show(&self, notice: &AttentionNotice, on_click: OnClick) -> io::Result<()> {
            self.0.borrow_mut().push((notice.clone(), on_click));
            Ok(())
        }
    }

    fn commands(ctx: &Context) -> Vec<ViewportCommand> {
        let out = ctx.run_ui(RawInput::default(), |_| {});
        let commands = out.viewport_output[&ViewportId::ROOT].commands.clone();
        // Nothing is painted here.
        let mut textures = out.textures_delta;
        textures.clear();
        commands
    }

    #[test]
    fn a_click_restores_the_window_and_names_the_agent() {
        let (watch, ctx, kept) = (
            Arc::new(Watch::default()),
            Context::default(),
            Kept::default(),
        );
        let mut tracker = AttentionTracker::default();
        let item = json!({ "seq": 1, "lane_id": "lane-1", "lane_name": "An agent",
            "kind": "needs-approval", "at": 1, "notify": true });
        let feed = |items: Value| json!({ "epoch": "e", "items": items });
        notify(&watch, &mut tracker, &kept, &feed(json!([])), &ctx);
        notify(&watch, &mut tracker, &kept, &feed(json!([item])), &ctx);
        // The same reply again shows nothing twice.
        notify(&watch, &mut tracker, &kept, &feed(json!([item])), &ctx);
        let mut shown = kept.0.into_inner();
        assert_eq!(shown.len(), 1);
        let (notice, click) = shown.remove(0);
        assert_eq!(notice.title, "An agent needs your approval");
        assert_eq!(watch.take_clicked(), None);
        click();
        assert_eq!(watch.take_clicked().as_deref(), Some("lane-1"));
        let sent = commands(&ctx);
        assert!(
            sent.starts_with(&[ViewportCommand::Minimized(false), ViewportCommand::Focus]),
            "{sent:?}"
        );
    }

    #[test]
    fn only_busy_agents_count() {
        let reply = r#"{"ok":true,"data":{"lanes":[{"status":"working"},{"status":"needs-approval"},{"status":"awaiting-input"},{"status":"error"}]}}"#;
        assert_eq!(data(reply).as_ref().and_then(working), Some(2));
        assert_eq!(data(r#"{"ok":false,"error":"no"}"#), None);
        assert_eq!(data("<html>"), None);
    }
}
