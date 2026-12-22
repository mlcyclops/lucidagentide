// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `chat` area: transcript and main composer. Porting notes: `PORTING.md` here.

pub mod answer;
pub mod composer;
pub mod events;
pub mod images;
mod json;
pub mod judgment;
pub mod queue;
pub mod stall;
pub mod steps;
pub mod stop_guard;
pub mod subagent;
pub mod toolfail;
pub mod transcript;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::Ui;

use self::composer::{Composer, ComposerAction, ComposerOpts};
use self::events::{ChatEvent, NdjsonSplitter};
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

type Inbox = Arc<Mutex<VecDeque<Incoming>>>;

/// The conversation area.
#[derive(Debug)]
pub struct ChatArea {
    transcript: Transcript,
    composer: Composer,
    inbox: Inbox,
    request_id: Option<String>,
}

impl Default for ChatArea {
    fn default() -> Self {
        Self {
            transcript: Transcript::new(),
            composer: Composer::new(ComposerOpts::default()),
            inbox: Arc::default(),
            request_id: None,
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

fn push(inbox: &Inbox, items: impl IntoIterator<Item = Incoming>) {
    inbox
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(items);
}

fn failure_notice(e: &EngineError) -> Notice {
    Notice::new(
        NoticeKind::Error,
        format!("Could not reach the engine: {e}."),
    )
}

impl ChatArea {
    fn drain(&mut self) {
        let items: Vec<_> = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for item in items {
            match item {
                Incoming::Event(e) => self.transcript.apply(&e),
                Incoming::Notice(n) => self.transcript.push_notice(n),
                Incoming::End => self.transcript.settle(),
            }
        }
    }

    fn send(&mut self, text: String, ctx: &AreaCtx<'_>) {
        let id = request_id();
        let body = format!(
            "{{\"text\":{},\"requestId\":{}}}",
            json::quote(&text),
            json::quote(&id)
        );
        self.request_id = Some(id);
        self.transcript.push_user(text);
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::post("/api/chat", body),
            Box::new(move |reply| {
                let mut items = Vec::new();
                match reply {
                    Ok(body) => {
                        let mut sp = NdjsonSplitter::new();
                        let lines = sp.push(body.as_bytes()).into_iter().chain(sp.finish());
                        // A line that is not an event is skipped, as streamNdjson does.
                        let events: Vec<_> =
                            lines.filter_map(|l| ChatEvent::parse(&l).ok()).collect();
                        // stream_end.ts: no terminal event means the stream dropped mid-turn.
                        let dropped = !events.iter().any(ChatEvent::is_terminal);
                        items.extend(events.into_iter().map(Incoming::Event));
                        if dropped {
                            items.push(Incoming::Event(ChatEvent::Token(
                                events::STREAM_DROPPED_NOTICE.to_owned(),
                            )));
                        }
                    }
                    Err(e) => items.push(Incoming::Notice(failure_notice(&e))),
                }
                items.push(Incoming::End);
                push(&inbox, items);
            }),
        );
    }

    fn stop(&mut self, ctx: &AreaCtx<'_>) {
        let body = self.request_id.as_deref().map_or_else(
            || "{}".to_owned(),
            |id| format!("{{\"requestId\":{}}}", json::quote(id)),
        );
        let inbox = Arc::clone(&self.inbox);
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
                push(&inbox, items);
            }),
        );
    }
}

impl Area for ChatArea {
    fn id(&self) -> AreaId {
        AreaId::Chat
    }

    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        self.drain();
        self.transcript.ui(ui);
    }

    fn composer_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain();
        match self.composer.ui(ui, self.transcript.is_running()) {
            Some(ComposerAction::Send(text)) => {
                self.send(text, ctx);
                self.drain();
            }
            Some(ComposerAction::Stop) => self.stop(ctx),
            None => {}
        }
    }
}
