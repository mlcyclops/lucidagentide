// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `chat` area: transcript and main composer. Porting notes: `PORTING.md` here.

pub mod answer;
pub mod composer;
pub mod events;
pub mod images;
mod jsnum;
pub mod judgment;
pub mod queue;
pub mod stall;
pub mod steps;
pub mod stop_guard;
pub mod subagent;
pub mod toolfail;
pub mod transcript;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{OutputCommand, Ui};
use lucid_ui_kit::widgets::ToastOpts;

use self::composer::attach_menu::PlusMenuConfig;
use self::composer::{Composer, ComposerAction, ComposerOpts};
use self::events::{ChatEvent, NdjsonSplitter, STREAM_DROPPED_NOTICE};
use self::transcript::{Notice, NoticeKind, Transcript};
use super::{Area, AreaCtx, AreaId, EngineCall, EngineError};

/// What an engine reply lands in the area's inbox.
#[derive(Debug)]
enum Incoming {
    Event(ChatEvent),
    Notice(Notice),
    /// The reply body ended; settles a turn that sent no `done`.
    End,
}

/// Inbox items tagged with the send they belong to; [`ChatArea::drain`] drops older ones.
type Inbox = Arc<Mutex<VecDeque<(u64, Incoming)>>>;

/// The conversation area.
#[derive(Debug)]
pub struct ChatArea {
    transcript: Transcript,
    composer: Composer,
    inbox: Inbox,
    /// Bumped on every Send and Stop; replies tagged with an older value are stale.
    seq: u64,
    request_id: Option<String>,
    turn_id: Option<String>,
}

impl Default for ChatArea {
    fn default() -> Self {
        Self {
            transcript: Transcript::new(),
            composer: Composer::new(
                ComposerOpts::default().with_attachments(PlusMenuConfig::full()),
            ),
            inbox: Arc::default(),
            seq: 0,
            request_id: None,
            turn_id: None,
        }
    }
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(ChatArea::default())
}

/// A request id unique to this process (bridge.ts uses `crypto.randomUUID()`; the engine only
/// matches it back on cancel and attach).
fn request_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("req-{t:x}-{}", N.fetch_add(1, Ordering::Relaxed))
}

fn push(inbox: &Inbox, seq: u64, items: impl IntoIterator<Item = Incoming>) {
    inbox
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(items.into_iter().map(|i| (seq, i)));
}

fn failure_notice(e: &EngineError) -> Notice {
    Notice::new(
        NoticeKind::Error,
        format!("Could not reach the engine: {e}."),
    )
}

/// The inbox items of a `/api/chat` reply body: its events up to and including the first
/// terminal one, or (no terminal event) the dropped-stream notice, then the end marker.
fn reply_items(body: &str) -> Vec<Incoming> {
    let mut sp = NdjsonSplitter::new();
    let mut items = Vec::new();
    let mut terminal = false;
    // A line that is not an event is skipped, as streamNdjson does.
    for e in sp
        .push(body.as_bytes())
        .into_iter()
        .chain(sp.finish())
        .filter_map(|l| ChatEvent::parse(&l).ok())
    {
        terminal = e.is_terminal();
        items.push(Incoming::Event(e));
        if terminal {
            break;
        }
    }
    if !terminal {
        // stream_end.ts: no terminal event means the stream dropped mid-turn; readChat reports it
        // through onRecovery as a failed connection.
        items.push(Incoming::Event(ChatEvent::Connection {
            state: "failed".to_owned(),
            message: STREAM_DROPPED_NOTICE.to_owned(),
        }));
    }
    items.push(Incoming::End);
    items
}

impl ChatArea {
    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let items: Vec<_> = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .filter(|(seq, _)| *seq == self.seq)
            .map(|(_, i)| i)
            .collect();
        for item in items {
            match item {
                Incoming::Event(e) => {
                    if let Some(id) = e.turn_id() {
                        self.turn_id = Some(id);
                    }
                    if let ChatEvent::Block {
                        tool,
                        reason,
                        severity,
                        findings,
                        quarantined,
                        ..
                    } = &e
                        && *quarantined != Some(false)
                    {
                        // app.ts onBlock: the inline line plus this toast.
                        let mut meta = format!("tool={tool} \u{b7} severity={severity}");
                        if !findings.is_empty() {
                            let _ = write!(meta, " \u{b7} {findings}");
                        }
                        let mut t = ToastOpts::new("Tool call quarantined", format!("{reason}."));
                        t.meta = Some(meta);
                        ctx.toast(t);
                    }
                    self.transcript.apply(&e);
                }
                Incoming::Notice(n) => self.transcript.push_notice(n),
                Incoming::End => self.transcript.settle(),
            }
        }
    }

    fn send(&mut self, text: String, ctx: &AreaCtx<'_>) {
        let id = request_id();
        // bridge.ts streamChat: `images` and `attachments` (staged file ids) only when present.
        let out = self.composer.take_outgoing();
        let mut body = serde_json::json!({ "text": text, "requestId": id });
        if !out.images.is_empty() {
            body["images"] = out
                .images
                .iter()
                .map(|b| serde_json::json!({ "data": b.data, "mimeType": b.mime_type }))
                .collect();
        }
        let ids: Vec<String> = out.files.iter().map(|a| a.id.clone()).collect();
        if !ids.is_empty() {
            body["attachments"] = ids.clone().into();
        }
        let body = body.to_string();
        let settler = self.composer.settler();
        self.seq += 1;
        self.request_id = Some(id);
        self.turn_id = None;
        self.transcript.push_user(text);
        let (inbox, seq) = (Arc::clone(&self.inbox), self.seq);
        ctx.engine().call(
            EngineCall::post("/api/chat", body),
            Box::new(move |reply| {
                // The files leave the bar once the engine took the turn; a failed send puts
                // them back, ready (app.ts settleFiles).
                settler.settle(ids, reply.is_ok());
                let items = match reply {
                    Ok(body) => reply_items(&body),
                    Err(e) => vec![Incoming::Notice(failure_notice(&e)), Incoming::End],
                };
                push(&inbox, seq, items);
            }),
        );
    }

    fn stop(&mut self, ctx: &AreaCtx<'_>) {
        // dev.ts /api/chat/cancel: the turn by id once a snapshot named it, else the request.
        let body = match (&self.turn_id, &self.request_id) {
            (Some(t), _) => serde_json::json!({ "turnId": t }).to_string(),
            (None, Some(r)) => serde_json::json!({ "requestId": r }).to_string(),
            (None, None) => "{}".to_owned(),
        };
        self.seq += 1;
        let (inbox, seq) = (Arc::clone(&self.inbox), self.seq);
        ctx.engine().call(
            EngineCall::post("/api/chat/cancel", body),
            Box::new(move |reply| {
                let items = match reply {
                    Ok(_) => vec![Incoming::End],
                    // app.ts showTurnReconnect text on a failed Stop.
                    Err(e) => vec![Incoming::Notice(Notice::new(
                        NoticeKind::Error,
                        format!("Stop was not confirmed: {e}. Reconnect or try Stop again."),
                    ))],
                };
                push(&inbox, seq, items);
            }),
        );
    }
}

impl Area for ChatArea {
    fn id(&self) -> AreaId {
        AreaId::Chat
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
        // The kit's markdown opens links itself (egui OpenUrl); areas never do. Take the ones the
        // transcript emitted this draw and hand each to the shell's checked opener instead.
        let before = ui.ctx().output(|o| o.commands.len());
        self.transcript.ui(ui);
        let urls = ui.ctx().output_mut(|o| {
            let tail = o.commands.split_off(before.min(o.commands.len()));
            let mut urls = Vec::new();
            for c in tail {
                match c {
                    OutputCommand::OpenUrl(u) => urls.push(u.url),
                    other => o.commands.push(other),
                }
            }
            urls
        });
        for url in urls {
            if let Err(e) = ctx.open_external(&url) {
                ctx.toast(ToastOpts::new("Link not opened", format!("{e}.")));
            }
        }
    }

    fn composer_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
        match self.composer.ui_with(ui, self.transcript.is_running(), ctx) {
            Some(ComposerAction::Send(text)) => {
                self.send(text, ctx);
                self.drain(ctx);
            }
            Some(ComposerAction::Stop) => self.stop(ctx),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_stops_at_first_terminal_and_flags_drops() {
        let items = reply_items(
            "{\"type\":\"token\",\"text\":\"a\"}\n{\"type\":\"done\"}\n{\"type\":\"token\",\"text\":\"b\"}\n",
        );
        assert_eq!(items.len(), 3, "{items:?}");
        let items = reply_items("{\"type\":\"token\",\"text\":\"a\"}\n");
        assert!(
            matches!(&items[1], Incoming::Event(ChatEvent::Connection { message, .. }) if message == STREAM_DROPPED_NOTICE),
            "{items:?}"
        );
    }
}
