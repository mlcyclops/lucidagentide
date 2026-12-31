// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The curtain in front of a file the agent wrote (`curtainGate`): the engine is asked whether it
//! resolves, again for a write still landing, and only what this panel can draw gets through. The
//! verdict is [`crate::preview_curtain`]'s. The original also renders a page out of sight first; here
//! no web view starts before the user looks, so a page that turns out blank says so in the panel.

use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::knowledge::encode_uri_component;
use lucid_api::workspace::PreviewProbeInfo;
use serde_json::Value;

use super::Web;
use super::doc::{self, Target};
use super::local::{self, Checked};
use crate::areas::{AreaCtx, EngineCall};
use crate::preview_curtain::{
    CurtainInput, CurtainProbe, CurtainVerdict, PROBE_RETRY_MS, classify_curtain, should_reprobe,
};

/// Why a page, a drawing or a PDF does not get through.
const NEEDS_WEB_VIEW: &str = "it needs the web view, which is not in this build yet";
/// The probe could not be asked or read.
const NO_ANSWER: &str = "the engine did not answer";

/// What the gate has to say.
#[derive(Debug)]
pub(super) enum Step {
    /// Ask again later.
    Wait,
    /// Show it.
    Through,
    /// It rendered nothing, or could not be shown: the toast's line.
    Refused(String),
}

/// One target behind the curtain. Dropping it drops the answer still coming.
#[derive(Debug)]
pub(super) struct Gate {
    pub(super) path: String,
    /// The user asked for it, so a refusal is said out loud.
    pub(super) requested: bool,
    attempt: u32,
    inbox: Arc<Mutex<Option<CurtainProbe>>>,
    /// The egui time of the next probe.
    retry_at: Option<f64>,
    /// A server on this computer has its own check.
    local: Option<local::Check>,
}

impl Gate {
    /// Starts the gate for `path` (already unquoted and not empty).
    pub(super) fn new(path: String, ctx: &AreaCtx<'_>) -> Self {
        let mut gate = Self {
            path,
            requested: false,
            attempt: 0,
            inbox: Arc::default(),
            retry_at: None,
            local: None,
        };
        gate.ask(ctx);
        gate
    }

    /// Seconds until the next probe is due, for the repaint that sends it.
    pub(super) fn due_in(&self, now: f64) -> Option<f64> {
        match &self.local {
            Some(check) => check.due_in(now),
            None => self.retry_at.map(|at| (at - now).max(0.0)),
        }
    }

    fn ask(&mut self, ctx: &AreaCtx<'_>) {
        self.inbox = Arc::default();
        let reply_to = Arc::clone(&self.inbox);
        if let Some(server) = local::server(&self.path) {
            self.local = Some(local::Check::new(server, None, ctx));
        } else if doc::classify(&self.path) == Target::Remote {
            // Never fetched from here: only whether the site is approved is asked.
            let https = self.path.to_ascii_lowercase().starts_with("https://");
            let path = format!(
                "/api/preview/egress-check?url={}",
                encode_uri_component(&self.path)
            );
            ctx.engine().call(
                EngineCall::get(path),
                Box::new(move |r| {
                    let allowed = r.ok().and_then(|body| {
                        let reply: Value = serde_json::from_str(&body).ok()?;
                        reply.get("data")?.get("allow")?.as_bool()
                    });
                    let resolves = https && allowed == Some(true);
                    let why = match allowed {
                        None => NO_ANSWER,
                        Some(_) => "the site is not approved for preview",
                    };
                    *reply_to.lock().unwrap_or_else(PoisonError::into_inner) = Some(CurtainProbe {
                        resolves,
                        kind: Some("remote".to_owned()),
                        error: (!resolves).then(|| why.to_owned()),
                        ..CurtainProbe::default()
                    });
                }),
            );
            return;
        }
        let path = format!(
            "/api/preview/probe?path={}",
            encode_uri_component(&self.path)
        );
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |r| {
                let probe = r
                    .ok()
                    .and_then(|body| read(&body))
                    .unwrap_or_else(|| CurtainProbe {
                        error: Some(NO_ANSWER.to_owned()),
                        ..CurtainProbe::default()
                    });
                *reply_to.lock().unwrap_or_else(PoisonError::into_inner) = Some(probe);
            }),
        );
    }

    /// Moves the gate on. `own` is this window's engine port.
    pub(super) fn poll(&mut self, web: Web, own: Option<u16>, ctx: &AreaCtx<'_>) -> Step {
        if web == Web::None && doc::classify(&self.path) == Target::Remote {
            return refused(CurtainVerdict::Error, NEEDS_WEB_VIEW);
        }
        if let Some(check) = &mut self.local {
            return match check.poll(own, ctx) {
                Checked::Wait => Step::Wait,
                Checked::Ready => Step::Through,
                Checked::NotApproved => refused(
                    CurtainVerdict::Error,
                    "the site is not approved for preview",
                ),
                Checked::Refused(why) | Checked::Down(why) => refused(CurtainVerdict::Error, &why),
            };
        }
        if let Some(at) = self.retry_at {
            if ctx.time() >= at {
                self.retry_at = None;
                self.ask(ctx);
            }
            return Step::Wait;
        }
        let answered = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(probe) = answered else {
            return Step::Wait;
        };
        // The write is announced when its tool call opens: give a missing or empty file time.
        if should_reprobe(&probe, self.attempt) {
            self.attempt += 1;
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "a pause of well under a minute"
            )]
            let pause = PROBE_RETRY_MS as f64 / 1000.0;
            self.retry_at = Some(ctx.time() + pause);
            return Step::Wait;
        }
        let decision = classify_curtain(&CurtainInput {
            probe: Some(&probe),
            paint: None,
            looks: 0,
            loaded: false,
            elapsed_ms: 0,
        });
        match decision.verdict {
            CurtainVerdict::Blank | CurtainVerdict::Error => {
                refused(decision.verdict, &decision.reason)
            }
            _ if web == Web::None
                && matches!(probe.kind.as_deref(), Some("html" | "svg" | "pdf")) =>
            {
                refused(CurtainVerdict::Error, NEEDS_WEB_VIEW)
            }
            _ => Step::Through,
        }
    }
}

fn refused(verdict: CurtainVerdict, reason: &str) -> Step {
    let what = if verdict == CurtainVerdict::Blank {
        "rendered nothing"
    } else {
        "could not be shown"
    };
    Step::Refused(format!("It {what}: {reason}."))
}

/// The probe in the engine's reply body.
pub(super) fn read(body: &str) -> Option<CurtainProbe> {
    let mut reply: Value = serde_json::from_str(body).ok()?;
    let data = reply.get_mut("data")?.take();
    let info: PreviewProbeInfo = serde_json::from_value(data).ok()?;
    Some(CurtainProbe {
        resolves: info.resolves,
        kind: info.kind,
        bytes: info.bytes,
        status: info.status,
        error: info.error,
    })
}
