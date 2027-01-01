// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A group whose answer is made from one request and nothing the front door holds: the front door checks the UI token,
//! reads the body, holds the group's guard when it has state files, and runs [`Local::answer`] on a thread that may
//! block. A group registers itself with `FrontDoor::with_locals`.

use crate::chat::stream::Lines;
use std::convert::Infallible;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use hyper::body::{Body, Bytes, Frame};
use hyper::header::{HeaderMap, HeaderName};
use hyper::{Method, StatusCode};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::file_body::Slice;
use crate::reports::{AskEngine, saved_names};
use crate::side::Side;

/// How long a group waits for an answer of the TypeScript engine.
const ASK_WAIT: Duration = Duration::from_secs(10);

/// How a group asks the TypeScript engine, as the app does. The front door that serves the group fills it.
#[derive(Default)]
pub struct Asker(OnceLock<(AskEngine, Handle)>);

impl fmt::Debug for Asker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Asker").finish_non_exhaustive()
    }
}

impl Asker {
    /// Called on the runtime, whose handle a later question from a thread of its own goes by.
    pub(crate) fn fill(&self, ask: AskEngine) {
        let _ = self.0.set((ask, Handle::current()));
    }

    /// The status and body of `GET path`, `None` when the engine does not answer in time. Blocks, so it is only for
    /// the thread of [`Local::answer`].
    pub(crate) fn get(&self, path: &'static str) -> Option<(StatusCode, Bytes)> {
        self.ask(Method::GET, path, Bytes::new())
    }

    /// The same of `POST path` with this JSON.
    pub(crate) fn post(&self, path: &'static str, body: Bytes) -> Option<(StatusCode, Bytes)> {
        self.ask(Method::POST, path, body)
    }

    fn ask(&self, method: Method, path: &'static str, body: Bytes) -> Option<(StatusCode, Bytes)> {
        let (ask, runtime) = self.0.get()?;
        let asked = ask(method, path, body);
        runtime
            .block_on(async { timeout(ASK_WAIT, asked).await })
            .ok()?
            .ok()
    }

    /// The names of the keys the user saved in the vault, from whoever owns the group `settings`, or why there are
    /// none to go by. Blocks.
    pub(crate) fn saved_key_names(&self) -> Result<Vec<String>, String> {
        let (status, body) = self
            .get("/api/vault/list")
            .ok_or("the engine did not name the saved keys")?;
        saved_names(status, &body)
    }
}

/// A number as `JSON.stringify` writes it: a whole one without a fraction, and what is not finite as `null`.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "a whole number in range"
)]
pub fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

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
    /// The `Range` header.
    pub range: Option<&'a str>,
}

impl<'a> Asked<'a> {
    /// A request.
    #[must_use]
    pub const fn new(method: &'a str, path: &'a str, query: Option<&'a str>) -> Self {
        Self {
            method,
            path,
            query,
            range: None,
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

/// The writing end of a [`Feed`].
#[derive(Debug, Clone)]
pub struct Writer(mpsc::UnboundedSender<Bytes>);

impl Writer {
    /// One line of NDJSON. A window that went away is not an error: the work goes on.
    pub fn line(&self, event: &Value) {
        let mut line = event.to_string();
        line.push('\n');
        let _ = self.0.send(line.into());
    }

    /// Whether the window has let go of the stream.
    pub(crate) fn closed(&self) -> bool {
        self.0.is_closed()
    }

    /// One that does not keep the stream open.
    pub(crate) fn weak(&self) -> WeakWriter {
        WeakWriter(self.0.downgrade())
    }
}

/// A [`Writer`] that does not keep its stream open.
#[derive(Debug)]
pub(crate) struct WeakWriter(mpsc::WeakUnboundedSender<Bytes>);

impl WeakWriter {
    /// The writer, while another one is there.
    pub(crate) fn upgrade(&self) -> Option<Writer> {
        self.0.upgrade().map(Writer)
    }
}

/// A body written while the answer is made. It ends when its last [`Writer`] is gone.
#[derive(Debug)]
pub struct Feed(mpsc::UnboundedReceiver<Bytes>);

impl Feed {
    /// A stream and what writes it.
    #[must_use]
    pub fn channel() -> (Writer, Self) {
        let (to, from) = mpsc::unbounded_channel();
        (Writer(to), Self(from))
    }
}

/// A stream is equal to itself only.
impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for Feed {}

impl Body for Feed {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let piece = self.0.poll_recv(cx);
        piece.map(|piece| piece.map(|bytes| Ok(Frame::data(bytes))))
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
    /// What its `new Response(text, { status })` sends.
    Words(StatusCode, &'static str),
    /// What its `json(value, status)` sends: never stored, with this status.
    Unstored(StatusCode, Bytes),
    /// The TypeScript engine answers: the request goes on with the body it came with. Only for a lent route.
    Pass,
    /// A reply with headers of its own, and a part of a file or nothing as its body.
    Raw {
        /// The status.
        status: StatusCode,
        /// The headers, nothing else is added.
        headers: Vec<(&'static str, String)>,
        /// What is sent.
        body: Option<Slice>,
    },
    /// NDJSON as `ndjsonStream` of `desktop/chat_stream.ts` sends it: 200, never stored.
    Stream(Feed),
    /// Bytes with headers of their own, such as a download. A value that cannot be a header's fails the request.
    File {
        /// The status.
        status: StatusCode,
        /// The headers, all of them.
        headers: Vec<(HeaderName, String)>,
        /// The body.
        body: Bytes,
    },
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

    /// Whether this request may carry the UI token as `t` in its query, for a `src` that cannot set a header.
    fn query_token(&self, _asked: &Asked<'_>) -> bool {
        false
    }

    /// Whether this is a lent route that carries a token only the TypeScript engine knows, so that it goes on unread
    /// without the check of the UI token.
    fn engine_token(&self, _asked: &Asked<'_>) -> bool {
        false
    }

    /// Whether this route is also opened by a token that is not the UI's, which the group checks itself
    /// ([`answer_for`](Self::answer_for)).
    fn opens_to_others(&self, _asked: &Asked<'_>) -> bool {
        false
    }

    /// Whether an agent's tools call this route, which then need not carry the UI token: a request without it goes to
    /// [`Local::answer_agent`], which checks the sender itself.
    fn agent_route(&self, _asked: &Asked<'_>) -> bool {
        false
    }

    /// The answer to a request of an [`Local::agent_route`] without the UI token, `sent` with it. Blocks.
    fn answer_agent(&self, _asked: &Asked<'_>, _sent: &HeaderMap, _body: &[u8]) -> Outcome {
        Outcome::Words(StatusCode::FORBIDDEN, "forbidden")
    }

    /// The group whose state this one writes although it has no files of its own: that group's guard is held over each
    /// request, so that no change of its owner is made in the middle of one.
    fn writes(&self) -> Option<&'static str> {
        None
    }

    /// Whether an answer needs the current workspace, which the settings name. While the engine that migrates and
    /// repairs them is down, such a request is refused.
    fn needs_workspace(&self) -> bool {
        false
    }

    /// The largest body of this request, for one that takes less than the front door does, and the answer to a
    /// larger one. Nothing of a larger one is kept.
    fn body_max(&self, _asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        None
    }

    /// Where the group asks the TypeScript engine, for one that does.
    fn asker(&self) -> Option<&Asker> {
        None
    }

    /// The answer to a request that is a stream of events, for a group that has such routes. Blocks.
    fn lines(&self, _asked: &Asked<'_>, _body: &[u8]) -> Option<Lines> {
        None
    }

    /// The answer. Blocks.
    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome;

    /// The answer to a request that came with `other`, a token that is not the UI's, on a route that
    /// [`opens_to_others`](Self::opens_to_others). Blocks.
    fn answer_for(&self, asked: &Asked<'_>, body: &[u8], other: Option<&str>) -> Outcome {
        match other {
            None => self.answer(asked, body),
            Some(_) => Outcome::Words(StatusCode::FORBIDDEN, "forbidden"),
        }
    }

    /// The process of this group that works in the chat's folder: it is held while the TypeScript engine moves that
    /// folder.
    fn works_in_folder(&self) -> Option<Arc<Side>> {
        None
    }
}

/// The body as `await req.json()` gives it, or the answer to one that is no JSON.
///
/// # Errors
/// When the body is no JSON, for which the engine's handler throws.
pub fn body_json(body: &[u8]) -> Result<Value, Outcome> {
    lucid_base::json::from_slice(body).map_err(|e| Outcome::failed(&e))
}

/// `!!value`.
#[must_use]
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `desktop/ask_lucid_screen.ts` cuts by UTF-16 unit, so a body may end an emoji half way.
    #[test]
    fn a_body_with_half_an_emoji_reads_as_json_parse_reads_it() {
        let body = body_json(br#"{"command":"ls \ud83d"}"#).ok();
        assert_eq!(
            body.and_then(|b| b["command"].as_str().map(str::to_owned)),
            Some("ls \u{fffd}".to_owned())
        );
    }
}
