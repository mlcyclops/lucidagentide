// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Reads the settings behind [`Rules`] for the New agent form and the lane cards. Until the
//! lockdown setting is known, no model is allowed.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use serde_json::Value as Json;

use super::allowed::{LocalProviderRef, ManagedLock, Rules, enclave_provider_set};
use super::wire::data;
use crate::areas::{AreaCtx, EngineCall};

/// How long (s) after a failed read the settings are read again.
const RETRY_S: f64 = 10.0;

/// What is known about the settings.
#[derive(Debug, Default)]
pub(crate) enum Policy {
    /// Not every read answered yet.
    #[default]
    Loading,
    /// Every read answered.
    Known(Rules),
    /// A lockdown setting could not be read.
    Failed,
}

/// Replies written from engine callbacks. `Err` is a lockdown setting that could not be read.
#[derive(Debug, Default)]
struct Inbox {
    /// `/api/asksage` `only`: the user's lock.
    only: Option<Result<bool, ()>>,
    /// `/api/managed` `asksageOnly`: the org's lock.
    managed: Option<Result<ManagedLock, ()>>,
    /// `/api/local-providers`; a failed read lists none, so no enclave route is allowed.
    locals: Option<Vec<LocalProviderRef>>,
    /// `/api/auth`: a Claude account is connected; a failed read says no.
    claude_ok: Option<bool>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The settings and their reads, kept on the fleet between frames.
#[derive(Debug, Default)]
pub(crate) struct PolicyReads {
    state: Policy,
    /// Goes up whenever `state` is replaced.
    changes: u64,
    /// When the settings were last asked for, in `egui` input time (s).
    asked_at: Option<f64>,
    inbox: Arc<Mutex<Inbox>>,
}

impl PolicyReads {
    /// What is known now.
    pub(crate) fn state(&self) -> &Policy {
        &self.state
    }

    /// A number that differs after every change of [`Self::state`].
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    /// True when the settings are known and allow `model`.
    pub(crate) fn allows(&self, model: &str) -> bool {
        matches!(&self.state, Policy::Known(rules) if rules.allows(model))
    }

    /// Forgets the settings, as they may have changed; the next pump reads them again.
    pub(crate) fn reset(&mut self) {
        self.set(Policy::Loading);
        self.asked_at = None;
    }

    fn set(&mut self, state: Policy) {
        self.state = state;
        self.changes += 1;
    }

    /// Asks for the settings when due and lands the replies.
    pub(crate) fn pump(&mut self, now: f64, ctx: &AreaCtx<'_>) {
        let due = self
            .asked_at
            .is_none_or(|t| matches!(self.state, Policy::Failed) && now - t >= RETRY_S);
        if due {
            self.asked_at = Some(now);
            // A new inbox, so a late answer to an older read never lands.
            self.inbox = Arc::default();
            self.ask(ctx);
        }
        self.land();
    }

    fn ask(&self, ctx: &AreaCtx<'_>) {
        self.read(ctx, "/api/asksage", |i, d| {
            i.only = Some(flag(d, "only"));
        });
        self.read(ctx, "/api/managed", |i, d| {
            i.managed = Some(flag(d, "asksageOnly").map(|on| {
                if on {
                    ManagedLock::On
                } else {
                    ManagedLock::Off
                }
            }));
        });
        self.read(ctx, "/api/local-providers", |i, d| {
            i.locals = Some(locals_of(d));
        });
        self.read(ctx, "/api/auth", |i, d| {
            i.claude_ok = Some(claude_authed(d));
        });
    }

    /// Reads `path`; `land` gets the reply's `data`, `None` when the read failed.
    fn read(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        land: impl FnOnce(&mut Inbox, Option<&Json>) + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |r| {
                let d = r.ok().as_deref().and_then(data);
                land(&mut lock(&inbox), d.as_ref());
            }),
        );
    }

    /// Replaces the state once every read answered.
    fn land(&mut self) {
        let mut i = lock(&self.inbox);
        let Inbox {
            only: Some(only),
            managed: Some(managed),
            locals: Some(locals),
            claude_ok: Some(claude_ok),
        } = &*i
        else {
            return;
        };
        let state = match (only, managed) {
            (Ok(only), Ok(managed)) => Policy::Known(Rules {
                lockdown: (*only || *managed == ManagedLock::On)
                    .then(|| enclave_provider_set(locals, *managed)),
                claude_ok: *claude_ok,
            }),
            _ => Policy::Failed,
        };
        *i = Inbox::default();
        drop(i);
        self.set(state);
    }
}

/// A lockdown setting; a reply without it is a failed read, never "off".
fn flag(d: Option<&Json>, key: &str) -> Result<bool, ()> {
    d.and_then(|d| d.get(key)?.as_bool()).ok_or(())
}

/// The local providers. Only a literal `true` enables one or attests an enclave host.
fn locals_of(d: Option<&Json>) -> Vec<LocalProviderRef> {
    let on = |p: &Json, key: &str| p.get(key).and_then(Json::as_bool) == Some(true);
    d.and_then(|d| d.get("providers")?.as_array())
        .into_iter()
        .flatten()
        .map(|p| LocalProviderRef {
            omp_provider: p
                .get("ompProvider")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned(),
            enabled: on(p, "enabled"),
            enclave: on(p, "enclave"),
        })
        .collect()
}

/// `claudeAuthed`: the `anthropic` provider has a sign-in or a key.
fn claude_authed(d: Option<&Json>) -> bool {
    d.and_then(|d| d.get("majors")?.as_array())
        .into_iter()
        .flatten()
        .filter(|m| m.get("id").and_then(Json::as_str) == Some("anthropic"))
        .any(|m| {
            ["oauthActive", "keySet"]
                .into_iter()
                .any(|k| m.get(k).and_then(Json::as_bool) == Some(true))
        })
}

/// More than `secs` went by on the computer's clock between `last` and `now`. A clock that was set
/// back says no.
pub(crate) fn long_since(last: Option<SystemTime>, now: SystemTime, secs: f64) -> bool {
    last.and_then(|t| now.duration_since(t).ok())
        .is_some_and(|d| d.as_secs_f64() > secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_unknown_allows_no_model() {
        let mut p = PolicyReads::default();
        assert!(!p.allows("anthropic/claude-opus-5-5"), "loading");
        p.set(Policy::Failed);
        assert!(!p.allows("anthropic/claude-opus-5-5"), "failed");
        p.set(Policy::Known(Rules::default()));
        assert!(p.allows("anthropic/claude-opus-5-5"), "known, lockdown off");
        p.reset();
        assert!(!p.allows("anthropic/claude-opus-5-5"), "read again");
    }

    #[test]
    fn a_night_asleep_is_a_gap_and_a_frame_later_is_none() {
        use std::time::Duration;
        let t = SystemTime::UNIX_EPOCH + Duration::from_hours(500_000);
        let later = |d: Duration| t + d;
        assert!(!long_since(None, t, 5.0), "first frame");
        assert!(!long_since(Some(t), later(Duration::from_secs(1)), 5.0));
        assert!(long_since(Some(t), later(Duration::from_hours(8)), 5.0));
        assert!(
            !long_since(Some(later(Duration::from_mins(1))), t, 5.0),
            "clock set back"
        );
    }

    #[test]
    fn policy_waits_for_every_read_and_needs_both_locks() {
        let mut p = PolicyReads::default();
        lock(&p.inbox).only = Some(Ok(false));
        p.land();
        assert!(matches!(p.state(), Policy::Loading), "three reads are out");
        *lock(&p.inbox) = Inbox {
            only: Some(Ok(false)),
            managed: Some(Err(())),
            locals: Some(Vec::new()),
            claude_ok: Some(false),
        };
        p.land();
        assert!(matches!(p.state(), Policy::Failed), "org lock unreadable");
        assert_eq!(flag(Some(&serde_json::json!({})), "only"), Err(()));
    }
}
