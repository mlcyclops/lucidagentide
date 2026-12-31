// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A group whose answer is made from one request and nothing the front door holds: the front door checks the UI token,
//! reads the body, holds the group's guard when it has state files, and runs [`Local::answer`] on a thread that may
//! block. A group registers itself with `FrontDoor::with_locals`.

use std::fmt;

use hyper::StatusCode;
use hyper::body::Bytes;
use serde_json::Value;

/// What a request asks of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Asked<'a> {
    /// The method.
    pub method: &'a str,
    /// The path as the engine reads it.
    pub path: &'a str,
    /// The query, without its `?`.
    pub query: Option<&'a str>,
}

impl<'a> Asked<'a> {
    /// A request.
    #[must_use]
    pub const fn new(method: &'a str, path: &'a str, query: Option<&'a str>) -> Self {
        Self {
            method,
            path,
            query,
        }
    }

    /// The first value of `name` in the query, as `url.searchParams.get` gives it.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<String> {
        url::form_urlencoded::parse(self.query.unwrap_or_default().as_bytes())
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.into_owned())
    }
}

/// An answer to a request of a group.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// What the engine's `json()` sends: 200, never stored.
    Data(Bytes),
    /// What its `Response.json` sends, with this status.
    Status(StatusCode, String),
    /// The TypeScript engine answers: the request goes on with the body it came with. Only for a lent route.
    Pass,
}

impl Outcome {
    /// `json(value)`.
    #[must_use]
    pub fn json(value: &Value) -> Self {
        Self::Data(value.to_string().into())
    }

    /// `json({ ok: true, data })`.
    #[must_use]
    pub fn data(data: &impl serde::Serialize) -> Self {
        serde_json::to_value(data).map_or_else(
            |e| Self::failed(&e),
            |data| Self::json(&serde_json::json!({ "ok": true, "data": data })),
        )
    }

    /// `Response.json({ ok: false, error }, { status })`.
    #[must_use]
    pub fn error(status: StatusCode, error: &str) -> Self {
        Self::Status(
            status,
            serde_json::json!({ "ok": false, "error": error }).to_string(),
        )
    }

    /// For what the TypeScript engine answers with a thrown error. The cause goes to the log only.
    #[must_use]
    pub fn failed(cause: &dyn fmt::Display) -> Self {
        crate::log::log(format_args!("a request failed: {cause}"));
        Self::error(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

/// A group of the owner table that answers on its own.
pub trait Local: Send + Sync + fmt::Debug {
    /// The group's name in the owner table.
    fn group(&self) -> &'static str;

    /// Whether the group reads this request. One it does not is a lent route and goes on unread.
    fn takes(&self, _asked: &Asked<'_>) -> bool {
        true
    }

    /// Whether an answer needs the current workspace, which the settings name. While the engine that migrates and
    /// repairs them is down, such a request is refused.
    fn needs_workspace(&self) -> bool {
        false
    }

    /// The answer. Blocks.
    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome;
}

/// The body as `await req.json()` gives it, or the answer to one that is no JSON.
///
/// # Errors
/// When the body is no JSON, for which the engine's handler throws.
pub fn body_json(body: &[u8]) -> Result<Value, Outcome> {
    serde_json::from_slice(body).map_err(|e| Outcome::failed(&e))
}

/// `String(value ?? "")` of a value of a body.
#[must_use]
pub fn js_string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| js_string(Some(v)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
        Some(other) => other.to_string(),
    }
}
