// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/ailoc_log.ts`: the GUI-owned, lock-free AI-LOC ledger mirrors completed successful
//! mutations for the dashboard. Only paths, attribution, and authoritative line counts are persisted,
//! never authored code.
use crate::ailoc_read::{AiLocSample, ailoc_log_path};
use crate::turn_recovery::snowflake_next;
use serde_json::{Map, Value};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// A completed mutation with counts established by the capture tracker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiLocCapture {
    /// Model that made the change.
    pub model: String,
    /// Attributed author identity.
    pub identity: String,
    /// Where the identity came from.
    pub identity_source: String,
    /// Repository the change landed in.
    pub repo: String,
    /// Changed file path, if known.
    pub file_path: Option<String>,
    /// Tool that made the mutation.
    pub tool: String,
    /// Lines added.
    pub added: f64,
    /// Lines removed.
    pub removed: f64,
    /// Owning session id, if any.
    pub session_id: Option<String>,
}

/// True for internal tool/device URIs (`/^([a-z][a-z0-9+.-]*):\/\//i`), except file:// and http(s)://
/// which stay real file/web paths (#483).
pub fn is_internal_uri(p: &str) -> bool {
    let b = p.as_bytes();
    if !b.first().is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    let end = b
        .iter()
        .position(|c| !(c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-')))
        .unwrap_or(b.len());
    if !b[end..].starts_with(b"://") {
        return false;
    }
    let scheme = &p[..end];
    !["file", "http", "https"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s))
}

/// `Number.isSafeInteger`.
fn is_safe_integer(x: f64) -> bool {
    x.is_finite() && x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_991.0
}

fn or_default(s: &str, d: &str) -> String {
    if s.is_empty() { d } else { s }.to_string()
}

/// Best-effort append. Empty changes, invalid counts and internal URIs never produce a sample; any
/// write failure yields None (provenance failure must never break the chat).
pub fn record_ailoc(c: &AiLocCapture, log_path: Option<&Path>) -> Option<AiLocSample> {
    if c.file_path
        .as_deref()
        .is_some_and(|f| !f.is_empty() && is_internal_uri(f))
    {
        return None;
    }
    let (added, removed) = (c.added, c.removed);
    if !is_safe_integer(added)
        || !is_safe_integer(removed)
        || added < 0.0
        || removed < 0.0
        || (added == 0.0 && removed == 0.0)
    {
        return None;
    }
    // Saturate: a clock past u64 milliseconds is unreachable in practice.
    let ts = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "JS Date.now() is an f64; epoch millis stay below 2^53"
    )]
    let ts_f = ts as f64;
    let sample = AiLocSample {
        id: snowflake_next(),
        ts: ts_f,
        model: or_default(&c.model, "unknown"),
        identity: or_default(&c.identity, "unknown"),
        identity_source: or_default(&c.identity_source, "unknown"),
        repo: c.repo.clone(),
        file_path: c.file_path.clone(),
        tool: or_default(&c.tool, "edit"),
        added,
        removed,
        session_id: c.session_id.clone().filter(|s| !s.is_empty()),
    };
    // JSON.stringify key order; safe integers print without a fraction (and -0 as 0).
    let mut o = Map::new();
    o.insert("id".into(), Value::from(sample.id.as_str()));
    o.insert("ts".into(), Value::from(ts));
    o.insert("model".into(), Value::from(sample.model.as_str()));
    o.insert("identity".into(), Value::from(sample.identity.as_str()));
    o.insert(
        "identitySource".into(),
        Value::from(sample.identity_source.as_str()),
    );
    o.insert("repo".into(), Value::from(sample.repo.as_str()));
    o.insert(
        "filePath".into(),
        sample.file_path.as_deref().map_or(Value::Null, Value::from),
    );
    o.insert("tool".into(), Value::from(sample.tool.as_str()));
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "added/removed are checked safe integers above, so the cast is exact"
    )]
    let (added_i, removed_i) = (added as i64, removed as i64);
    o.insert("added".into(), Value::from(added_i));
    o.insert("removed".into(), Value::from(removed_i));
    if let Some(s) = &sample.session_id {
        o.insert("sessionId".into(), Value::from(s.as_str()));
    }
    let mut line = Value::Object(o).to_string();
    line.push('\n');
    let default_path;
    let path = if let Some(p) = log_path {
        p
    } else {
        default_path = ailoc_log_path()?;
        &default_path
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?
        .write_all(line.as_bytes())
        .ok()?;
    Some(sample)
}
