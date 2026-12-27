// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One HTTP request to an engine on `127.0.0.1`, with one deadline and a size cap.
//!
//! The request is HTTP/1.0, as the health check of `lucid_models::engine_discovery` sends it: the reply
//! ends at its `Content-Length` or when the engine closes, and a chunked reply is refused. Redirects are
//! not followed.

use std::fmt::Write as _;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The most bytes of a reply that are read. The job list with its run history is the largest reply.
const CAP: usize = 16 * 1024 * 1024;

/// A request to the engine.
pub(crate) struct Request<'a> {
    pub(crate) method: &'a str,
    /// Path and query, already encoded.
    pub(crate) path: &'a str,
    pub(crate) headers: &'a [(&'a str, &'a str)],
    pub(crate) body: Option<&'a str>,
    /// For the whole exchange: connect, send and read.
    pub(crate) timeout: Duration,
}

/// The engine's answer.
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

impl Reply {
    /// Status 200 to 299.
    pub(crate) fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body as JSON, as `res.json()` reads it (a leading byte order mark is dropped).
    pub(crate) fn json(&self) -> Option<Value> {
        let text = std::str::from_utf8(&self.body).ok()?;
        serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Send `request` to the engine on `port` and read its answer.
pub(crate) fn send(port: u16, request: &Request<'_>) -> io::Result<Reply> {
    let mut head = format!(
        "{} {} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\nConnection: close\r\n",
        request.method, request.path
    );
    for (name, value) in request.headers {
        // A line break in a value would start a header of its own.
        if value.contains(['\r', '\n']) || name.contains(['\r', '\n', ':']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a header holds a line break",
            ));
        }
        let _ = write!(head, "{name}: {value}\r\n");
    }
    let body = request.body.unwrap_or("");
    if request.body.is_some() || request.method != "GET" {
        let _ = write!(head, "Content-Length: {}\r\n", body.len());
    }
    head.push_str("\r\n");
    head.push_str(body);

    let deadline = Instant::now() + request.timeout;
    let left = || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the engine did not answer in time",
            ))
        } else {
            Ok(left)
        }
    };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, left()?)?;
    stream.set_write_timeout(Some(left()?))?;
    stream.write_all(head.as_bytes())?;
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        if let Some(done) = parse(&raw, Peer::Sending)? {
            return Ok(done);
        }
        stream.set_read_timeout(Some(left()?))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) if raw.len() + n > CAP => return Err(invalid("the engine's reply is too large")),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // What a read deadline gives on unix and on Windows.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                left()?;
            }
            Err(e) => return Err(e),
        }
    }
    parse(&raw, Peer::Closed)?.ok_or_else(|| invalid("the engine's reply was cut off"))
}

/// Whether more bytes can still arrive.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Peer {
    Sending,
    Closed,
}

/// `None` while more bytes are needed.
fn parse(raw: &[u8], peer: Peer) -> io::Result<Option<Reply>> {
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.strip_prefix("HTTP/1."))
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| invalid("the engine's reply has no status line"))?;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(invalid("a chunked reply to an HTTP/1.0 request"));
        }
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("the engine's reply has a bad length"))?,
            );
        }
    }
    let body = &raw[end + 4..];
    let body = match length {
        Some(n) => body.get(..n),
        None => (peer == Peer::Closed).then_some(body),
    };
    Ok(body.map(|b| Reply {
        status,
        body: b.to_vec(),
    }))
}

/// `encodeURIComponent`.
pub(crate) fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_ends_at_its_length_or_when_the_engine_closes() {
        let whole = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        let got = parse(whole, Peer::Sending).expect("parses").expect("whole");
        assert_eq!((got.status, got.body.as_slice()), (200, &b"{}"[..]));
        assert!(got.ok());
        // Without a length the body ends at close.
        let open = b"HTTP/1.1 404 Not Found\r\n\r\nno";
        assert!(parse(open, Peer::Sending).expect("parses").is_none());
        let got = parse(open, Peer::Closed).expect("parses").expect("closed");
        assert_eq!((got.status, got.ok()), (404, false));
        // A body shorter than its length is not a reply.
        let short = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n{}";
        assert!(parse(short, Peer::Closed).expect("parses").is_none());
        assert!(
            parse(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
                Peer::Closed
            )
            .is_err()
        );
        assert!(parse(b"nonsense\r\n\r\n", Peer::Closed).is_err());
    }

    #[test]
    fn a_header_with_a_line_break_is_not_sent() {
        let request = Request {
            method: "POST",
            path: "/",
            headers: &[("x-lucid-token", "a\r\nx-other: b")],
            body: None,
            timeout: Duration::from_millis(10),
        };
        let refused = send(1, &request).err().map(|e| e.kind());
        assert_eq!(refused, Some(io::ErrorKind::InvalidInput));
    }

    #[test]
    fn a_path_part_is_encoded_as_the_typescript_encodes_it() {
        assert_eq!(encode_component("job_a-1.b~c"), "job_a-1.b~c");
        assert_eq!(encode_component("a b/c?d&e"), "a%20b%2Fc%3Fd%26e");
        assert_eq!(encode_component("\u{e9}"), "%C3%A9");
    }
}
