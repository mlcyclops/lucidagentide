// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One HTTP request to an engine on `127.0.0.1`, with one deadline and a size cap.
//!
//! The request is HTTP/1.0, as the health check of `lucid_models::engine_discovery` sends it, and the
//! reply is read by the same reader (`parse_http_reply`). Redirects are not followed.

use std::fmt::Write as _;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use lucid_models::engine_discovery::{HttpReply, Peer, parse_http_reply};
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
    pub(crate) location: Option<String>,
    /// The `Content-Encoding` of a body that is still encoded. Only [`exchange`] gives one.
    pub(crate) encoding: Option<String>,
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

impl From<HttpReply> for Reply {
    fn from(reply: HttpReply) -> Self {
        Self {
            status: reply.status,
            body: reply.body,
            location: reply.location,
            encoding: reply.encoding,
        }
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// What a reply that Bun's `fetch` takes begins with.
const HTTP: &[u8] = b"HTTP/1.";

/// The error of a peer that does not speak HTTP. Not `InvalidData`: the TypeScript cannot read it either.
fn not_http() -> io::Error {
    io::Error::other("the reply is not HTTP")
}

/// Send `request` to the engine on `port` and read its answer. An encoded reply is refused.
pub(crate) fn send(port: u16, request: &Request<'_>) -> io::Result<Reply> {
    let reply = exchange(port, request)?;
    if reply.encoding.is_some() {
        return Err(invalid("an encoded reply"));
    }
    Ok(reply)
}

/// [`send`], handing on an encoded reply with its body as sent.
pub(crate) fn exchange(port: u16, request: &Request<'_>) -> io::Result<Reply> {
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
        if let Some(done) = parse_http_reply(&raw, Peer::Sending)? {
            return Ok(done.into());
        }
        stream.set_read_timeout(Some(left()?))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) if raw.len() + n > CAP => return Err(invalid("the engine's reply is too large")),
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                let start = raw.len().min(HTTP.len());
                if raw[..start] != HTTP[..start] {
                    return Err(not_http());
                }
            }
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
            // Bun takes a reply that ends this way; this reader cannot tell that it is whole.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset && raw.starts_with(HTTP) => {
                return Err(invalid("the engine's reply ended in a reset"));
            }
            Err(e) => return Err(e),
        }
    }
    // Nothing at all is no reply, not one this reader refuses.
    if raw.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the engine closed without a reply",
        ));
    }
    if !raw.starts_with(HTTP) {
        return Err(not_http());
    }
    parse_http_reply(&raw, Peer::Closed)?
        .map(Reply::from)
        .ok_or_else(|| invalid("the engine's reply was cut off"))
}

/// Where a `Location` met at `path` on `port` leads, when that is HTTP on `127.0.0.1` or `localhost`.
/// `None` for every other place: this client asks no other.
pub(crate) fn redirect_target(port: u16, path: &str, location: &str) -> Option<(u16, String)> {
    let location = location.split('#').next().unwrap_or_default();
    let absolute = location
        .get(..5)
        .filter(|scheme| scheme.eq_ignore_ascii_case("http:"))
        .map(|_| &location[5..])
        .or_else(|| location.starts_with("//").then_some(location));
    if let Some(rest) = absolute {
        let rest = rest.strip_prefix("//")?;
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (authority, 80),
        };
        let local = host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost");
        let slash = if tail.starts_with('/') { "" } else { "/" };
        return local.then(|| (port, format!("{slash}{tail}")));
    }
    // Another scheme.
    if location
        .split(['/', '?'])
        .next()
        .is_some_and(|first| first.contains(':'))
    {
        return None;
    }
    let base = path.split('?').next().unwrap_or_default();
    let next = if location.starts_with('/') {
        location.to_owned()
    } else if location.starts_with('?') {
        format!("{base}{location}")
    } else {
        let folder = &base[..=base.rfind('/')?];
        format!("{folder}{location}")
    };
    // A space or a control byte would end the request line.
    next.bytes().all(|b| b > b' ').then_some((port, next))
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
    fn a_redirect_is_followed_on_this_machine_only() {
        let to = |location| redirect_target(80, "/api/health", location);
        let on = |port, path: &str| Some((port, path.to_owned()));
        assert_eq!(to("/login"), on(80, "/login"));
        assert_eq!(to("login#top"), on(80, "/api/login"));
        assert_eq!(to("?a=1"), on(80, "/api/health?a=1"));
        assert_eq!(to("http://127.0.0.1:5/x"), on(5, "/x"));
        assert_eq!(to("HTTP://LocalHost:5"), on(5, "/"));
        assert_eq!(to("//localhost:5?q"), on(5, "/?q"));
        for elsewhere in [
            "http://192.0.2.1/x",
            "//example.com/x",
            "http://127.0.0.1.example.com/x",
            "http://user@127.0.0.1:5/x",
            "http://example.com:80@127.0.0.1.test/",
            "https://127.0.0.1:5/x",
            "file:///etc/passwd",
            "/a b",
        ] {
            assert_eq!(to(elsewhere), None, "{elsewhere}");
        }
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
