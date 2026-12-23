// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One engine read, parsed once when it lands. A reply that fails, times out or does not parse
//! sets `failed` and keeps the last value, so nothing ever reads as empty or zero.

use std::borrow::Cow;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use crate::areas::{AreaCtx, EngineCall, EngineError};

/// After this long an unanswered read counts as failed and may be asked again.
const DEADLINE_S: f64 = 30.0;

type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

/// `raw` with every unpaired `\uD800`..`\uDFFF` escape replaced, so one cut emoji in one string
/// does not fail the whole reply.
fn whole_surrogates(raw: &str) -> Cow<'_, str> {
    fn unit(b: &[u8], at: usize) -> Option<u16> {
        if b.get(at) != Some(&b'\\') || b.get(at + 1) != Some(&b'u') {
            return None;
        }
        let hex = std::str::from_utf8(b.get(at + 2..at + 6)?).ok()?;
        u16::from_str_radix(hex, 16).ok()
    }
    let b = raw.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        let Some(u) = unit(b, i) else {
            i += 2;
            continue;
        };
        let low = |v: u16| (0xDC00..=0xDFFF).contains(&v);
        if (0xD800..=0xDBFF).contains(&u) && unit(b, i + 6).is_some_and(low) {
            i += 12;
            continue;
        }
        if (0xD800..=0xDFFF).contains(&u) {
            // Same length, so the offsets hold.
            out.get_or_insert_with(|| b.to_vec())[i..i + 6].copy_from_slice(b"\\uFFFD");
        }
        i += 6;
    }
    match out.and_then(|o| String::from_utf8(o).ok()) {
        Some(o) => Cow::Owned(o),
        None => Cow::Borrowed(raw),
    }
}

/// `data` of an `{ ok: true, data }` body.
fn envelope(body: &str) -> Option<Value> {
    let mut v: Value = serde_json::from_str(&whole_surrogates(body)).ok()?;
    if v.get("ok") != Some(&Value::Bool(true)) {
        return None;
    }
    Some(v.get_mut("data")?.take())
}

/// A read of one route.
pub(super) struct Feed<T> {
    path: &'static str,
    parse: fn(Value) -> Option<T>,
    slot: Option<Slot>,
    asked_at: f64,
    /// The last reply that could be read.
    pub(super) value: Option<T>,
    /// The last call gave nothing usable.
    pub(super) failed: bool,
}

impl<T> fmt::Debug for Feed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Values may carry account data: never printed.
        f.debug_struct("Feed")
            .field("path", &self.path)
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

impl<T> Feed<T> {
    pub(super) fn new(path: &'static str, parse: fn(Value) -> Option<T>) -> Self {
        Self {
            path,
            parse,
            slot: None,
            asked_at: 0.0,
            value: None,
            failed: false,
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.slot.is_some()
    }

    /// Reads the route, unless a read is already out.
    pub(super) fn ask(&mut self, ctx: &AreaCtx<'_>) {
        if !self.pending() {
            self.send(ctx, EngineCall::get(self.path));
        }
    }

    /// Makes `call` in place of the plain read, dropping the reply of one that is out.
    pub(super) fn send(&mut self, ctx: &AreaCtx<'_>, call: EngineCall) {
        let slot = Slot::default();
        let land = Arc::clone(&slot);
        ctx.engine().call(
            call,
            Box::new(move |r| *land.lock().unwrap_or_else(PoisonError::into_inner) = Some(r)),
        );
        self.asked_at = ctx.time();
        self.slot = Some(slot);
    }

    /// Lands a reply: `Some(true)` for one that could be read, `Some(false)` for a failure.
    pub(super) fn land(&mut self, now: f64) -> Option<bool> {
        let slot = self.slot.as_ref()?;
        let reply = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        let parsed = match reply {
            Some(r) => r.ok().and_then(|body| envelope(&body)).and_then(self.parse),
            None if now - self.asked_at > DEADLINE_S => None,
            None => return None,
        };
        self.slot = None;
        self.failed = parsed.is_none();
        if parsed.is_some() {
            self.value = parsed;
        }
        Some(!self.failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_surrogate_costs_one_character_not_the_reply() {
        let body = r#"{"ok":true,"data":["a\ud800b","\ud83d\ude00","\udc00","\\ud800"]}"#;
        let v = envelope(body).expect("readable");
        assert_eq!(v[0], "a\u{fffd}b");
        assert_eq!(v[1], "\u{1f600}");
        assert_eq!(v[2], "\u{fffd}");
        assert_eq!(v[3], "\\ud800", "an escaped backslash is no escape");
    }

    #[test]
    fn a_refusal_is_no_data() {
        assert!(envelope(r#"{"ok":false,"data":{}}"#).is_none());
        assert!(envelope(r#"{"ok":true}"#).is_none());
        assert!(envelope("<html>").is_none());
    }
}
