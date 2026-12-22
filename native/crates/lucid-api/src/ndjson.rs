// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The NDJSON turn-stream reader with mid-turn re-attach (`desktop/renderer/ndjson_stream.ts`, P-REATTACH.1).
//!
//! A chat turn's socket can die while the engine's turn keeps running. With a [`Reattach`] path the reader
//! reconnects there and adopts the same running turn; the turn's final `done` carries the full reply, so anything
//! missed reconciles. Only when re-attach is impossible does the user get the drop notice.

use std::time::Duration;

use serde_json::Value;
use tokio::time::{Instant, sleep, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::stream_end::{STREAM_DROPPED_NOTICE, StreamEndState, is_terminal, stream_end_events};
use crate::{ApiError, ChatEvent, Client, ConnectionState};

/// Attempts at re-attaching before the reader gives up. Bounds reconnects, never tool runtime.
const MAX_REATTACH: u32 = 60;
const REATTACH_NOTICE: &str =
    "[connection to the engine dropped - re-attaching to the running turn\u{2026}]";
const UNREACHABLE: &str = "[backend unreachable - is the GUI server running?]";
const OUT_OF_DATE: &str =
    "[backend is out of date - close the GUI server window and relaunch (launcher \u{2192} G)]";

/// Where and with what body to re-attach to a running turn after a drop.
pub struct Reattach<'a> {
    path: &'a str,
    body: &'a (dyn Fn() -> Value + Send + Sync),
}

impl std::fmt::Debug for Reattach<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reattach")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// How [`Client::stream_ndjson`] treats the end of a connection. Build with [`StreamOptions::new`].
#[derive(Debug)]
pub struct StreamOptions<'a> {
    tail: bool,
    reattach: Option<Reattach<'a>>,
    reattach_delay: Duration,
    connection_timeout: Duration,
    recovery_events: bool,
}

impl Default for StreamOptions<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> StreamOptions<'a> {
    /// No re-attach, no tail, defaults of 1 s between attempts and a 45 s idle deadline.
    pub fn new() -> Self {
        Self {
            tail: false,
            reattach: None,
            reattach_delay: Duration::from_secs(1),
            connection_timeout: Duration::from_secs(45),
            recovery_events: false,
        }
    }

    /// A live tail (fleet lane watch): a clean close with no terminal event is normal, never a drop.
    #[must_use]
    pub fn tail(mut self) -> Self {
        self.tail = true;
        self
    }

    /// Re-attach by sending a `POST` of `body()` to `path` after a drop. `body` is called per attempt, so it sees the latest
    /// turn id; it never resends the original prompt. Also turns on the per-connection idle deadline.
    #[must_use]
    pub fn reattach(mut self, path: &'a str, body: &'a (dyn Fn() -> Value + Send + Sync)) -> Self {
        self.reattach = Some(Reattach { path, body });
        self
    }

    /// Time between re-attach attempts (default 1 s).
    #[must_use]
    pub fn reattach_delay(mut self, delay: Duration) -> Self {
        self.reattach_delay = delay;
        self
    }

    /// Idle deadline per connection while re-attach is on (default 45 s, above the engine's 15 s pings). Any valid
    /// line resets it, so a healthy long tool has no total deadline.
    #[must_use]
    pub fn connection_timeout(mut self, timeout: Duration) -> Self {
        self.connection_timeout = timeout;
        self
    }

    /// Report recovery as [`ChatEvent::Connection`] events instead of assistant text, and end a failure with
    /// [`ApiError::Stream`] and no synthesized `done`, so the caller keeps the turn recoverable (`onRecovery`).
    #[must_use]
    pub fn recovery_events(mut self) -> Self {
        self.recovery_events = true;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadEnd {
    Aborted,
    Complete,
    Dropped,
    /// A pre-stream failure already emitted its explanation and `done`.
    Settled,
}

struct Sink<'s, F> {
    on_event: F,
    stop: &'s CancellationToken,
    recovery: bool,
}

impl<F: FnMut(ChatEvent)> Sink<'_, F> {
    fn emit(&mut self, ev: ChatEvent) {
        if !self.stop.is_cancelled() {
            (self.on_event)(ev);
        }
    }

    fn connection(&mut self, state: ConnectionState, message: &str) {
        self.emit(ChatEvent::Connection {
            state,
            message: message.to_owned(),
        });
    }

    fn fail(&mut self, message: &str) -> Result<ReadEnd, ApiError> {
        if self.stop.is_cancelled() {
            return Ok(ReadEnd::Aborted);
        }
        if self.recovery {
            self.connection(ConnectionState::Failed, message);
            if self.stop.is_cancelled() {
                return Ok(ReadEnd::Aborted);
            }
            return Err(ApiError::Stream(message.to_owned()));
        }
        self.emit(ChatEvent::Token(message.to_owned()));
        self.emit(ChatEvent::done(None));
        Ok(ReadEnd::Settled)
    }
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// One line of the wire, if it is an event envelope: an object with a string `type`. A torn line is nothing.
fn envelope(line: &[u8]) -> Option<Value> {
    let s = String::from_utf8_lossy(line);
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let v = parse_json(s).ok()?;
    v.get("type")?.as_str()?;
    Some(v)
}

/// Parses JSON as the engine's `JSON.parse` peers would: like [`serde_json::from_str`], but an
/// unpaired surrogate escape (a string cut mid-emoji) reads as U+FFFD instead of refusing the
/// whole document.
///
/// # Errors
///
/// The `serde_json` error when `s` is not JSON for any other reason.
pub fn parse_json(s: &str) -> serde_json::Result<Value> {
    serde_json::from_str(s).or_else(|e| match lone_surrogates_to_fffd(s) {
        Some(fixed) => serde_json::from_str(&fixed),
        None => Err(e),
    })
}

/// `JSON.parse` accepts an unpaired `\uD800`-`\uDFFF` escape (the engine cuts text mid-emoji); `serde_json` does
/// not. Rewrite each unpaired one to `\ufffd`, the character the renderer shows for it. `None` if there is none.
fn lone_surrogates_to_fffd(s: &str) -> Option<String> {
    fn unit(b: &[u8], i: usize) -> Option<u16> {
        if b.get(i) != Some(&b'\\') || b.get(i + 1) != Some(&b'u') {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(b.get(i + 2..i + 6)?).ok()?, 16).ok()
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut from, mut changed) = (0, 0, false);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match unit(b, i) {
            Some(0xD800..=0xDBFF) if matches!(unit(b, i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&s[from..i]);
                out.push_str("\\ufffd");
                i += 6;
                from = i;
                changed = true;
            }
            Some(_) => i += 6,
            None => i += 2,
        }
    }
    if !changed {
        return None;
    }
    out.push_str(&s[from..]);
    Some(out)
}

impl Client {
    /// POST `body` to `path` and feed each NDJSON event to `on_event` until the turn ends (`streamNdjson`).
    ///
    /// `stop` is the Stop button: cancelling it ends the read at once, emits nothing more, and returns `Ok`.
    /// Pings are swallowed. A drop with no re-attach (or after the re-attach budget) emits
    /// [`STREAM_DROPPED_NOTICE`] and a synthesized `done`, unless the stream is a tail.
    ///
    /// # Errors
    ///
    /// Only with [`StreamOptions::recovery_events`]: [`ApiError::Stream`] when the turn could not be read or
    /// recovered; the message has also been sent as a `Connection { state: Failed }` event.
    /// [`ApiError::Decode`] if `body` cannot be serialized.
    pub async fn stream_ndjson(
        &self,
        path: &str,
        body: &Value,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
        opts: &StreamOptions<'_>,
    ) -> Result<(), ApiError> {
        let mut sink = Sink {
            on_event,
            stop,
            recovery: opts.recovery_events,
        };
        let mut end = self.read_once(path, body, &mut sink, opts).await?;
        if let Some(re) = &opts.reattach {
            let mut hops = 0;
            while end == ReadEnd::Dropped && !stop.is_cancelled() && hops < MAX_REATTACH {
                hops += 1;
                if hops == 1 {
                    if opts.recovery_events {
                        sink.connection(ConnectionState::Reconnecting, REATTACH_NOTICE);
                    } else {
                        sink.emit(ChatEvent::Token(format!("\n{REATTACH_NOTICE}\n")));
                    }
                }
                tokio::select! {
                    () = stop.cancelled() => return Ok(()),
                    () = sleep(opts.reattach_delay) => {}
                }
                end = self
                    .read_once(re.path, &(re.body)(), &mut sink, opts)
                    .await?;
            }
        }
        if end == ReadEnd::Dropped {
            if opts.recovery_events && !stop.is_cancelled() && !opts.tail {
                sink.fail(STREAM_DROPPED_NOTICE)?;
            }
            for ev in stream_end_events(StreamEndState {
                aborted: stop.is_cancelled(),
                terminal_done: false,
                tail: opts.tail,
            })
            .1
            {
                sink.emit(ev);
            }
        }
        Ok(())
    }

    async fn read_once<F: FnMut(ChatEvent)>(
        &self,
        path: &str,
        body: &Value,
        sink: &mut Sink<'_, F>,
        opts: &StreamOptions<'_>,
    ) -> Result<ReadEnd, ApiError> {
        let stop = sink.stop;
        if stop.is_cancelled() {
            return Ok(ReadEnd::Aborted);
        }
        let idle = opts.reattach.as_ref().map(|_| opts.connection_timeout);
        let touch = || idle.map(|d| Instant::now() + d);
        // Includes an engine that accepts the POST but never sends response headers.
        let mut deadline = touch();
        let req = self.post(path, body)?;
        let sent = tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(ReadEnd::Aborted),
            () = until(deadline) => return Ok(ReadEnd::Dropped),
            r = req.send() => r,
        };
        let Ok(mut res) = sent else {
            // The POST may have started work before its answer was lost: adopt it through attach, never resend.
            if opts.reattach.is_some() {
                return Ok(ReadEnd::Dropped);
            }
            return sink.fail(UNREACHABLE);
        };
        let status = res.status().as_u16();
        if opts.reattach.is_some() && (status == 408 || status == 429 || status >= 500) {
            return Ok(ReadEnd::Dropped);
        }
        if status == 404 {
            return sink.fail(OUT_OF_DATE);
        }
        if !res.status().is_success() {
            return sink.fail(&format!("[backend error {status}]"));
        }
        deadline = touch();
        let mut buf: Vec<u8> = Vec::new();
        let mut terminal = false;
        // One wire line: emits it and says whether it ended the turn.
        let line = |raw: &[u8], deadline: &mut Option<Instant>, sink: &mut Sink<'_, F>| -> bool {
            let Some(v) = envelope(raw) else { return false };
            *deadline = touch();
            let kind = v.get("type").and_then(Value::as_str).unwrap_or_default();
            if kind == "ping" {
                return false;
            }
            let end = is_terminal(kind);
            sink.emit(ChatEvent::from_value(v));
            end
        };
        // Dropping `res` on return cancels the socket, including after a terminal event the engine left open.
        loop {
            let chunk = tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = until(deadline) => break,
                c = res.chunk() => c,
            };
            match chunk {
                Ok(Some(bytes)) => {
                    buf.extend_from_slice(&bytes);
                    while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                        let rest = buf.split_off(nl + 1);
                        terminal |= line(&buf[..nl], &mut deadline, sink);
                        buf = rest;
                        if terminal {
                            break;
                        }
                    }
                }
                Ok(None) => {
                    terminal |= line(&buf, &mut deadline, sink);
                    break;
                }
                // A broken socket: classified below.
                Err(_) => break,
            }
            if terminal {
                break;
            }
        }
        if stop.is_cancelled() {
            return Ok(ReadEnd::Aborted);
        }
        Ok(if terminal || opts.tail {
            ReadEnd::Complete
        } else {
            ReadEnd::Dropped
        })
    }
}

#[cfg(test)]
mod tests {
    use super::envelope;

    // The engine truncates text mid-emoji and JS `JSON.stringify` writes the orphan half as `\ud83d`.
    // `JSON.parse` accepts it; the renderer then shows it as U+FFFD (what UTF-8 encoding of a lone
    // surrogate yields). The event must survive, with the orphan as U+FFFD and real pairs intact.
    #[test]
    fn keeps_an_event_with_a_lone_surrogate() {
        let v = envelope(br#"{"type":"token","text":"hi \ud83d","ok":"\ud83d\ude00","lo":"\ude00x","esc":"\\ud83d"}"#).expect("event kept");
        assert_eq!(v["text"], "hi \u{fffd}");
        assert_eq!(v["ok"], "\u{1f600}");
        assert_eq!(v["lo"], "\u{fffd}x");
        assert_eq!(v["esc"], "\\ud83d");
    }
}
