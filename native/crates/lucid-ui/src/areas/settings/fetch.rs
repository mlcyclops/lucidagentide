// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine calls for the cards: one [`Fetch`] per route a card reads, plus [`Call`] for the
//! one-shot actions (save, test, remove). Both land the reply in a shared slot the card reads on a
//! later frame, as the `Engine` contract asks. Replies are parsed with `serde_json`; a body that
//! is not JSON is an error the card shows, never a silent default.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::Ui;
use lucid_ui_kit::parts::NoteTone;
use lucid_ui_kit::parts::form::{Span, note_rich, skeleton};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value;

use crate::areas::omp_lists::{FRESH_CONFIG, is_old};
use crate::areas::{AreaCtx, EngineCall, EngineError};

type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

/// Where a read stands. Every card draws all four honestly.
#[derive(Clone, PartialEq, Default)]
pub(crate) enum Load {
    /// Not asked yet.
    #[default]
    Idle,
    /// Asked, no reply yet.
    Loading,
    /// The parsed reply.
    Ready(Value),
    /// The call failed or the body was not JSON; the text is safe to show.
    Failed(String),
}

// Replies can hold settings and keys (the developer switch answers with the whole config), so
// no `Debug` here prints a reply body: only where the read or action stands.
impl fmt::Debug for Load {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Idle => f.write_str("Idle"),
            Self::Loading => f.write_str("Loading"),
            Self::Ready(_) => f.write_str("Ready(..)"),
            Self::Failed(why) => f.debug_tuple("Failed").field(why).finish(),
        }
    }
}

fn start(ctx: &AreaCtx<'_>, call: EngineCall) -> Slot {
    start_keeping(ctx, call, |body| body)
}

/// [`start`] whose slot holds only what `keep` makes of the reply's body.
fn start_keeping(
    ctx: &AreaCtx<'_>,
    call: EngineCall,
    keep: impl FnOnce(String) -> String + Send + 'static,
) -> Slot {
    let slot: Slot = Arc::default();
    let sink = Arc::clone(&slot);
    ctx.engine().call(
        call,
        Box::new(move |r| {
            let kept = r.map(keep);
            *sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(kept);
        }),
    );
    slot
}

fn take(slot: &Slot) -> Option<Load> {
    let r = slot.lock().unwrap_or_else(PoisonError::into_inner).take()?;
    Some(match r {
        Ok(body) => match lucid_base::json::parse(&body) {
            Ok(v) => Load::Ready(v),
            Err(_) => Load::Failed("The engine sent a reply LUCID could not read.".to_owned()),
        },
        Err(EngineError::NotStarted) => Load::Failed("The engine is not running.".to_owned()),
        Err(e) => Load::Failed(e.to_string()),
    })
}

/// One GET route a card reads, fetched the first time it is shown and again on [`Fetch::reload`].
#[derive(Default)]
pub(crate) struct Fetch {
    path: &'static str,
    slot: Option<Slot>,
    state: Load,
    /// Asked when the reply is from before omp's start.
    again: Option<&'static str>,
    /// The read in flight is that second one.
    second: bool,
}

impl Fetch {
    /// A fetch of `path` (not started).
    pub(crate) fn new(path: &'static str) -> Self {
        Self {
            path,
            slot: None,
            state: Load::Idle,
            again: None,
            second: false,
        }
    }

    /// `/api/config` for a card: the last known list, then omp's own.
    pub(crate) fn omp_list() -> Self {
        Self {
            again: Some(FRESH_CONFIG),
            ..Self::new("/api/config")
        }
    }

    /// Starts the call if it never ran, lands a reply if one came, and returns the state.
    /// The previous value stays shown while a reload is in flight (`hydrateSettings`).
    pub(crate) fn poll(&mut self, ctx: &AreaCtx<'_>) -> &Load {
        self.land(ctx);
        &self.state
    }

    /// [`Self::poll`], telling whether a reply came.
    pub(crate) fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        if self.state == Load::Idle && self.slot.is_none() {
            self.state = Load::Loading;
            self.slot = Some(start(ctx, EngineCall::get(self.path)));
        }
        let mut landed = false;
        if let Some(slot) = &self.slot
            && let Some(l) = take(slot)
        {
            self.slot = None;
            landed = true;
            let old = matches!(&l, Load::Ready(v) if is_old(v));
            let second = std::mem::take(&mut self.second);
            // A second read that failed leaves the first answer shown.
            if !second || matches!(l, Load::Ready(_)) {
                self.state = l;
            }
            // Every first read that is old asks once more, also after a reload.
            if old
                && !second
                && let Some(path) = self.again
            {
                self.second = true;
                self.slot = Some(start(ctx, EngineCall::get(path)));
            }
        }
        landed
    }

    /// The current state without polling.
    pub(crate) fn state(&self) -> &Load {
        &self.state
    }

    /// Takes `value` as the current reply (a POST answered with the new state), dropping any read
    /// in flight.
    pub(crate) fn set(&mut self, value: Value) {
        self.state = Load::Ready(value);
        self.slot = None;
    }

    /// Changes the reply shown, if there is one. A read in flight still lands and replaces it.
    pub(crate) fn amend(&mut self, change: impl FnOnce(&mut Value)) {
        if let Load::Ready(v) = &mut self.state {
            change(v);
        }
    }

    /// Whether a read is in flight (the value shown may be old).
    pub(crate) fn pending(&self) -> bool {
        self.slot.is_some()
    }

    /// Asks again; the old value stays until the new one lands.
    pub(crate) fn reload(&mut self, ctx: &AreaCtx<'_>) {
        if self.state == Load::Idle {
            self.state = Load::Loading;
        }
        self.second = false;
        self.slot = Some(start(ctx, EngineCall::get(self.path)));
    }
}

impl fmt::Debug for Fetch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fetch")
            .field("path", &self.path)
            .field("pending", &self.slot.is_some())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// A one-shot action (POST or DELETE). [`Call::poll`] returns its result once.
#[derive(Default)]
pub(crate) struct Call {
    slot: Option<Slot>,
}

impl fmt::Debug for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call").field("busy", &self.busy()).finish()
    }
}

impl Call {
    /// Sends `call`, replacing any action still in flight.
    pub(crate) fn send(&mut self, ctx: &AreaCtx<'_>, call: EngineCall) {
        self.slot = Some(start(ctx, call));
    }

    /// [`Call::send`] for a reply that says more than the card may hold (settings, keys): only what
    /// `keep` takes from it is stored, and the rest is dropped as the reply arrives.
    pub(crate) fn send_keeping(
        &mut self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        keep: fn(&Value) -> Value,
    ) {
        self.slot = Some(start_keeping(ctx, call, move |body| {
            // An empty body is no JSON either, so it reads as an unreadable reply.
            lucid_base::json::parse(&body).map_or_else(|_| String::new(), |v| keep(&v).to_string())
        }));
    }

    /// Whether an action is in flight (its button shows busy and stays disabled).
    pub(crate) fn busy(&self) -> bool {
        self.slot.is_some()
    }

    /// The result, once: `Ok(reply)` or `Err(message to show)`.
    pub(crate) fn poll(&mut self) -> Option<Result<Value, String>> {
        let l = take(self.slot.as_ref()?)?;
        self.slot = None;
        Some(match l {
            Load::Ready(v) => Ok(v),
            Load::Failed(why) => Err(why),
            Load::Idle | Load::Loading => return None,
        })
    }
}

/// Why the engine did not do what a POST asked; `None` when it did.
pub(crate) fn refusal(r: &Result<Value, String>) -> Option<String> {
    let why = match r {
        Ok(v) if b(v, "ok") => return None,
        Ok(v) => s(v, "error"),
        Err(why) => why,
    };
    let why = if why.is_empty() {
        "The engine did not confirm it."
    } else {
        why
    };
    Some(why.to_owned())
}

/// Says that a change was not made, and why.
pub(crate) fn not_done(ctx: &AreaCtx<'_>, title: &str, why: String) {
    ctx.toast(
        ToastOpts::new(title, why)
            .tone(ToastTone::Danger)
            .timeout(6000.0),
    );
}

/// Draws the loading and error states every card shares; returns the value when ready.
pub(crate) fn ready<'a>(ui: &mut Ui, load: &'a Load) -> Option<&'a Value> {
    match load {
        Load::Ready(v) => Some(v),
        Load::Idle | Load::Loading => {
            skeleton(ui, "Reading the current state");
            None
        }
        Load::Failed(why) => {
            note_rich(
                ui,
                NoteTone::Warn,
                "info",
                &[
                    Span::B("Could not load this card."),
                    Span::T(" "),
                    Span::T(why),
                ],
            );
            None
        }
    }
}

/// `v[key]` as a string, or "".
pub(crate) fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `v[key]` as a bool, or false.
pub(crate) fn b(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// `v[key]` as an array, or empty.
pub(crate) fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Call, Fetch, Load};
    use crate::areas::omp_lists::FRESH_CONFIG;
    use crate::areas::{AreaCtx, EngineCall, EngineError, HeldEngine, Requests};

    #[test]
    fn a_reply_with_secrets_is_cut_down_before_it_waits() {
        let (engine, requests) = (HeldEngine::default(), Requests::default());
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &engine);
        let mut call = Call::default();
        for (body, want) in [
            (
                r#"{"on":true,"apiKey":"sk-live-123"}"#,
                Ok(json!({ "on": true })),
            ),
            (
                "sk-live-123 is no JSON",
                Err("The engine sent a reply LUCID could not read.".to_owned()),
            ),
        ] {
            let ask = EngineCall::post("/api/ratelimits", "{}");
            call.send_keeping(&ctx, ask, |v| json!({ "on": v["on"] }));
            engine.release(Ok(body.to_owned()));
            let waiting = format!("{:?}", call.slot);
            assert!(!waiting.contains("sk-live-123"), "{waiting}");
            assert_eq!(call.poll(), Some(want));
        }
    }

    #[test]
    fn debug_never_prints_a_reply_body() {
        let mut f = Fetch::new("/api/config");
        f.state = Load::Ready(json!({ "data": { "apiKey": "sk-live-123" } }));
        let shown = format!("{f:?}");
        assert!(!shown.contains("sk-live-123"), "{shown}");
        assert!(shown.contains("/api/config"), "{shown}");
    }

    #[test]
    fn every_old_list_is_followed_by_one_question_for_omps_own() {
        const OLD: &str = r#"{"ok":true,"asOf":1,"data":[]}"#;
        const FRESH: &str = r#"{"ok":true,"data":[1]}"#;
        let (engine, requests) = (HeldEngine::default(), Requests::default());
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &engine);
        let asked = || -> Vec<String> { engine.pending().into_iter().map(|c| c.path).collect() };
        let ready = |body: &str| Load::Ready(serde_json::from_str(body).expect("json"));
        let mut f = Fetch::omp_list();

        f.poll(&ctx);
        assert_eq!(asked(), ["/api/config"]);
        engine.release(Ok(OLD.to_owned()));
        assert_eq!(*f.poll(&ctx), ready(OLD));
        assert_eq!(asked(), [FRESH_CONFIG]);
        engine.release(Ok(FRESH.to_owned()));
        assert_eq!(*f.poll(&ctx), ready(FRESH));
        assert_eq!(asked(), Vec::<String>::new());

        // A later reload that gets an old list again asks again.
        f.reload(&ctx);
        engine.release(Ok(OLD.to_owned()));
        assert_eq!(*f.poll(&ctx), ready(OLD));
        assert_eq!(asked(), [FRESH_CONFIG]);
        // The second answer is never followed by a third question, and a failed one leaves the first shown.
        engine.release(Err(EngineError::Failed("no omp".into())));
        assert_eq!(*f.poll(&ctx), ready(OLD));
        assert_eq!(asked(), Vec::<String>::new());
        f.reload(&ctx);
        engine.release(Ok(OLD.to_owned()));
        f.poll(&ctx);
        engine.release(Ok(OLD.to_owned()));
        assert_eq!(*f.poll(&ctx), ready(OLD));
        assert_eq!(asked(), Vec::<String>::new());
    }
}
