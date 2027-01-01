// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What was armed, and whether a wake may run it (port of `desktop/job_wake.ts`). The signature
//! is the TypeScript one byte for byte, so a job armed by either engine runs in the other.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac as _};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::store::{Due, Job, due_verdict};

/// How long before its time a wake may come.
const WAKE_LEAD_MS: i64 = 2 * 60_000;
const WAKE_SLACK_MS: i64 = 60_000;

/// The key that signs what was armed (`job_arm_key.ts`).
#[derive(Clone)]
pub struct ArmKey {
    key: Vec<u8>,
    /// It comes from the OS key store, so another program cannot read it from a file.
    pub sealed: bool,
}

impl std::fmt::Debug for ArmKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArmKey")
            .field("sealed", &self.sealed)
            .finish_non_exhaustive()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

impl ArmKey {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "as the TypeScript function takes it"
    )]
    /// The key, and whether it is sealed.
    #[must_use]
    pub fn new(key: Vec<u8>, sealed: bool) -> Self {
        Self { key, sealed }
    }

    /// `armKeyId`: which key signed, without telling it.
    #[must_use]
    pub fn id(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"lucid-job-arm-key-id\0");
        hash.update(&self.key);
        hex(&hash.finalize()).chars().take(16).collect()
    }

    /// `armSnapshot`: the signature over everything the user agreed to.
    #[must_use]
    pub fn snapshot(&self, job: &Job) -> Option<String> {
        let raw = |key: &str| job.0.get(key).cloned().unwrap_or(Value::Null);
        let target = |key: &str| {
            job.0
                .get("target")
                .and_then(|t| t.get(key))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mut canon = vec![
            raw("id"),
            raw("name"),
            json!([
                target("laneId"),
                target("name"),
                target("cwd"),
                target("model"),
                target("repo"),
            ]),
            raw("prompt"),
            raw("cron"),
            raw("autoApprove"),
            raw("maxMinutes"),
            raw("missed"),
            job.flag("once").into(),
        ];
        // `job.model || job.report`, as JavaScript reads them.
        if truthy(job.0.get("model")) || truthy(job.0.get("report")) {
            let model = job.0.get("model").filter(|v| !v.is_null()).cloned();
            canon.push(model.unwrap_or_else(|| "".into()));
            canon.push(job.flag("report").into());
        }
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).ok()?;
        mac.update(Value::Array(canon).to_string().as_bytes());
        Some(hex(&mac.finalize().into_bytes()))
    }

    /// `snapshotState`.
    #[must_use]
    pub fn state(&self, job: &Job) -> Signed {
        let stored = job.text("armedSnapshot");
        if stored.is_empty() {
            return Signed::Edited;
        }
        let by = job.text("armKeyId");
        if !by.is_empty() && by != self.id() {
            Signed::OtherKey
        } else if self.snapshot(job).as_deref() == Some(stored) {
            Signed::Ok
        } else {
            Signed::Edited
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "as the TypeScript function takes it"
    )]
    /// `editResigns`: an edit signs again only what was signed and stays armed.
    #[must_use]
    pub fn edit_resigns(&self, current: &Job, stays_armed: bool) -> bool {
        stays_armed
            && current.armed()
            && current.suspended().is_none()
            && self.state(current) == Signed::Ok
    }

    /// `armJob`: switched on, with a new wake nonce and this signature. `None` without a source of
    /// random bytes.
    #[must_use]
    pub fn arm(&self, job: &Job) -> Option<Job> {
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).ok()?;
        let mut armed = job.clone();
        armed.set("armed", true);
        let snapshot = self.snapshot(&armed)?;
        armed.set("wakeNonce", URL_SAFE_NO_PAD.encode(nonce));
        armed.set("armedSnapshot", snapshot);
        armed.set("armKeyId", self.id());
        Some(armed)
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Whether a job is what was armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a closed set")]
pub enum Signed {
    /// It is.
    Ok,
    /// It changed since, or was never signed.
    Edited,
    /// Another install's key signed it.
    OtherKey,
}

/// Why a wake is refused (`WakeRefusal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a closed set")]
pub enum Refusal {
    /// There is no such job.
    Unknown,
    /// Waking from outside is switched off.
    ExternalWakeDisabled,
    /// It is switched off.
    Disarmed,
    /// It waits to be armed again.
    Suspended,
    /// It was armed before wake nonces.
    UnarmedLegacy,
    /// The nonce is not the job's.
    Forged,
    /// Another install signed it.
    SignedElsewhere,
    /// It changed after it was armed.
    Edited,
    /// It runs now.
    AlreadyRunning,
    /// No fire is due or close.
    Stale,
}

impl Refusal {
    /// The word the answer carries.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::ExternalWakeDisabled => "external-wake-disabled",
            Self::Disarmed => "disarmed",
            Self::Suspended => "suspended",
            Self::UnarmedLegacy => "unarmed-legacy",
            Self::Forged => "forged",
            Self::SignedElsewhere => "signed-elsewhere",
            Self::Edited => "edited",
            Self::AlreadyRunning => "already-running",
            Self::Stale => "stale",
        }
    }
}

/// What a wake brings, and what the engine knows.
#[derive(Debug)]
pub struct Wake<'a> {
    /// The nonce it presents.
    pub nonce: &'a str,
    /// The time, in milliseconds.
    pub now: i64,
    /// The job runs now.
    pub running: bool,
    /// Whether a wake from outside is allowed at all.
    pub allow_external_wake: bool,
}

/// Compares without telling where two strings part.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// `wakeVerdict`: the fire a wake may run.
///
/// # Errors
/// Why it may run none.
pub fn wake_verdict(
    job: Option<&Job>,
    key: Option<&ArmKey>,
    wake: &Wake<'_>,
) -> Result<i64, Refusal> {
    let job = job.ok_or(Refusal::Unknown)?;
    if !wake.allow_external_wake {
        return Err(Refusal::ExternalWakeDisabled);
    }
    if !job.armed() {
        return Err(Refusal::Disarmed);
    }
    if job.suspended().is_some() {
        return Err(Refusal::Suspended);
    }
    let stored = job.text("wakeNonce");
    if stored.is_empty() {
        return Err(Refusal::UnarmedLegacy);
    }
    if wake.nonce.is_empty() || !same(stored, wake.nonce) {
        return Err(Refusal::Forged);
    }
    // Without a key no wake from outside is allowed (the key has to be sealed), so this is
    // not reached then.
    let key = key.ok_or(Refusal::ExternalWakeDisabled)?;
    match key.state(job) {
        Signed::Ok => {}
        Signed::OtherKey => return Err(Refusal::SignedElsewhere),
        Signed::Edited => return Err(Refusal::Edited),
    }
    if wake.running {
        return Err(Refusal::AlreadyRunning);
    }
    if let Due::Yes { fire_at, .. } = due_verdict(job, wake.now) {
        return Ok(fire_at);
    }
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "a time in ms"
    )]
    let next = job.next_fire_at(wake.now as f64);
    next.filter(|&next| {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a time in ms"
        )]
        let after_cursor = job.num("lastFireAt").is_none_or(|last| next as f64 > last);
        next - wake.now <= WAKE_LEAD_MS + WAKE_SLACK_MS && after_cursor
    })
    .ok_or(Refusal::Stale)
}
