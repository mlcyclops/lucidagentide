// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Origin, Host and token gates for the two loopback servers (port of `desktop/origin_guard.ts`).
//!
//! The TS leans on the WHATWG `URL` parser; std has none, so the subset the guards need lives in
//! `parse_url`. Not modeled (they fail closed, never open): IPv4 shorthand and hex hosts, IDNA/punycode
//! and percent-decoding in the host.

use std::collections::HashSet;

/// The guard-relevant parts of a request (TS `ReqShape`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReqShape {
    /// HTTP method, as given.
    pub method: String,
    /// Host header.
    pub host: Option<String>,
    /// Origin header (browsers stamp it on all cross-origin and all POST requests).
    pub origin: Option<String>,
    /// Content-Type header.
    pub content_type: Option<String>,
}

fn local_authorities(port: u16) -> [String; 3] {
    ["localhost", "127.0.0.1", "[::1]"].map(|h| format!("{h}:{port}"))
}

/// True iff the Host header names this loopback server (defeats DNS rebinding).
pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(h) = host.filter(|h| !h.is_empty()) else {
        return false;
    };
    let h = h.to_lowercase();
    local_authorities(port).contains(&h)
}

/// The single front gate for both local servers.
pub fn is_allowed_request(r: &ReqShape, port: u16) -> bool {
    if !host_allowed(r.host.as_deref(), port) {
        return false;
    }
    if ["GET", "HEAD", "OPTIONS"].contains(&r.method.to_uppercase().as_str()) {
        return true;
    }
    let origin_ok = match r.origin.as_deref().filter(|o| !o.is_empty()) {
        None => true,
        Some(o) => {
            parse_url(o).is_some_and(|u| local_authorities(port).contains(&u.host.to_lowercase()))
        }
    };
    let json_body = r
        .content_type
        .as_deref()
        .unwrap_or("")
        .to_lowercase()
        .contains("application/json");
    origin_ok && json_body
}

/// The guard-relevant headers of a request. Header names match case-insensitively; several values for one
/// name are joined with ", " (fetch `Headers.get`). The method is kept as given.
pub fn req_shape(method: &str, headers: &[(&str, &str)]) -> ReqShape {
    let get = |name: &str| {
        let vals: Vec<&str> = headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .collect();
        (!vals.is_empty()).then(|| vals.join(", "))
    };
    ReqShape {
        method: method.to_string(),
        host: get("host"),
        origin: get("origin"),
        content_type: get("content-type"),
    }
}

/// Compare a presented token with the expected one without an early exit. No token configured fails closed.
pub fn token_valid(provided: Option<&str>, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let Some(p) = provided.filter(|p| !p.is_empty()) else {
        return false;
    };
    let (p, e): (Vec<u16>, Vec<u16>) = (
        p.encode_utf16().collect(),
        expected.encode_utf16().collect(),
    );
    if p.len() != e.len() {
        return false;
    }
    p.iter().zip(&e).fold(0u16, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Input of [`api_authorized`] (TS `ApiAuthInput`). Its `Debug` gives the path, the lengths of the tokens that
/// came with the request and the two flags.
#[derive(Clone, Copy)]
pub struct ApiAuthInput<'a> {
    /// Request path.
    pub path: &'a str,
    /// Token from the auth header.
    pub header_token: Option<&'a str>,
    /// Token from `?t=`.
    pub query_token: Option<&'a str>,
    /// The UI's token.
    pub ui_token: &'a str,
    /// The agent's token.
    pub agent_token: &'a str,
    /// Routes that may carry a token as `?t=`.
    pub query_routes: &'a HashSet<String>,
    /// Routes the agent's token opens.
    pub agent_routes: &'a HashSet<String>,
    /// Routes a paired controller's token opens.
    pub controller_routes: Option<&'a HashSet<String>>,
    /// A paired controller's token checked out.
    pub controller_authorized: bool,
    /// A channel's token checked out.
    pub channel_authorized: bool,
    /// Routes a channel's token opens.
    pub channel_routes: Option<&'a HashSet<String>>,
}

impl std::fmt::Debug for ApiAuthInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiAuthInput")
            .field("path", &self.path)
            .field("header_token_len", &self.header_token.map(str::len))
            .field("query_token_len", &self.query_token.map(str::len))
            .field("controller_authorized", &self.controller_authorized)
            .field("channel_authorized", &self.channel_authorized)
            .finish_non_exhaustive()
    }
}

/// May this /api request proceed? Each token opens its own kind of route (UI, agent, controller) and anything
/// else is refused (fail-closed). Where `?t=` is read is kept as in the original.
pub fn api_authorized(i: &ApiAuthInput<'_>) -> bool {
    let query = if i.query_routes.contains(i.path) {
        i.query_token
    } else {
        None
    };
    if token_valid(i.header_token, i.ui_token) || token_valid(query, i.ui_token) {
        return true;
    }
    if i.controller_routes.is_some_and(|r| r.contains(i.path)) {
        return i.controller_authorized;
    }
    if !i.agent_routes.contains(i.path) {
        return false;
    }
    if i.channel_authorized {
        return i.channel_routes.is_some_and(|r| r.contains(i.path));
    }
    token_valid(i.header_token, i.agent_token) || token_valid(i.query_token, i.agent_token)
}

/// Is `url` a page served by THIS engine (http, loopback host, this port)?
pub fn is_engine_document(url: Option<&str>, port: u16) -> bool {
    let Some(u) = url.filter(|u| !u.is_empty()).and_then(parse_url) else {
        return false;
    };
    u.scheme == "http"
        && (u.hostname == "localhost" || u.hostname == "127.0.0.1")
        && u.port == port.to_string()
}

/// The parts of a WHATWG URL the guards read.
struct Url {
    scheme: String,
    hostname: String,
    /// "" when absent or the scheme's default.
    port: String,
    /// hostname plus `:port` when a non-default port is present.
    host: String,
}

const SPECIAL: [(&str, Option<u16>); 6] = [
    ("http", Some(80)),
    ("https", Some(443)),
    ("ws", Some(80)),
    ("wss", Some(443)),
    ("ftp", Some(21)),
    ("file", None),
];

fn parse_url(input: &str) -> Option<Url> {
    // Strip leading and trailing C0 controls and spaces, then tab and newlines anywhere.
    let s: String = input
        .trim_matches(|c: char| c <= '\u{20}')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let colon = s.find(':')?;
    let scheme = &s[..colon];
    let mut cs = scheme.chars();
    if !cs.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let special = SPECIAL.iter().find(|(n, _)| *n == scheme);
    let rest = &s[colon + 1..];
    let is_slash = |c: char| c == '/' || (special.is_some() && c == '\\');
    let authority = if special.is_some() {
        rest.trim_start_matches(is_slash)
    } else {
        let mut it = rest.chars();
        match (it.next(), it.next()) {
            (Some('/'), Some('/')) => &rest[2..],
            _ => "",
        }
    };
    let authority = &authority[..authority
        .find(|c: char| is_slash(c) || c == '?' || c == '#')
        .unwrap_or(authority.len())];
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host_raw, port_raw) = if hostport.starts_with('[') {
        let close = hostport.find(']')?;
        let after = &hostport[close + 1..];
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':')?),
        };
        (&hostport[..=close], port)
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    let hostname = if host_raw.starts_with('[') {
        format!("[{}]", ipv6(&host_raw[1..host_raw.len() - 1])?)
    } else if special.is_some() {
        special_host(host_raw, scheme == "file")?
    } else {
        host_raw.to_string()
    };
    let port = match port_raw {
        None | Some("") => String::new(),
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n: u32 = p.trim_start_matches('0').parse().unwrap_or(0);
            if p.trim_start_matches('0').len() > 5 || n > 65535 {
                return None;
            }
            // `file:` has no port; other special schemes drop their default.
            if scheme == "file" {
                return None;
            }
            // n <= 65535 was checked above, so the conversion always succeeds.
            if u16::try_from(n).is_ok_and(|n16| special.and_then(|(_, d)| *d) == Some(n16)) {
                String::new()
            } else {
                n.to_string()
            }
        }
    };
    let host = if port.is_empty() {
        hostname.clone()
    } else {
        format!("{hostname}:{port}")
    };
    Some(Url {
        scheme,
        hostname,
        port,
        host,
    })
}

/// A special-scheme host: lowercased ASCII, no forbidden code points. Non-ASCII is refused (IDNA not modeled).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS helper's isFile flag"
)]
fn special_host(h: &str, is_file: bool) -> Option<String> {
    if h.is_empty() {
        return is_file.then(String::new);
    }
    if !h.is_ascii()
        || h.chars()
            .any(|c| c <= '\u{20}' || c == '\u{7f}' || "#/:<>?@[\\]^|%".contains(c))
    {
        return None;
    }
    let l = h.to_ascii_lowercase();
    Some(if is_file && l == "localhost" {
        String::new()
    } else {
        l
    })
}

/// Parse and re-serialize an IPv6 literal (compressing the longest zero run), or None when invalid.
fn ipv6(s: &str) -> Option<String> {
    let (head, tail) = match s.split_once("::") {
        Some((h, t)) => (h, Some(t)),
        None => (s, None),
    };
    let groups = |part: &str, allow_v4: bool| -> Option<Vec<u16>> {
        if part.is_empty() {
            return Some(vec![]);
        }
        let items: Vec<&str> = part.split(':').collect();
        let mut out = Vec::new();
        for (i, it) in items.iter().enumerate() {
            if allow_v4 && i == items.len() - 1 && it.contains('.') {
                // `u8::from_str` takes a leading `+`; the URL parser does not.
                let o: Vec<u8> = it
                    .split('.')
                    .map(|x| {
                        x.bytes()
                            .all(|b| b.is_ascii_digit())
                            .then(|| x.parse().ok())
                            .flatten()
                    })
                    .collect::<Option<_>>()?;
                if o.len() != 4
                    || it
                        .split('.')
                        .any(|x| x.is_empty() || (x.len() > 1 && x.starts_with('0')))
                {
                    return None;
                }
                out.push(u16::from(o[0]) << 8 | u16::from(o[1]));
                out.push(u16::from(o[2]) << 8 | u16::from(o[3]));
            } else {
                if it.is_empty() || it.len() > 4 || !it.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                out.push(u16::from_str_radix(it, 16).ok()?);
            }
        }
        Some(out)
    };
    let all: Vec<u16> = match tail {
        None => {
            let g = groups(head, true)?;
            if g.len() != 8 {
                return None;
            }
            g
        }
        Some(t) => {
            let h = groups(head, false)?;
            let t = groups(t, true)?;
            if h.len() + t.len() > 7 {
                return None;
            }
            let mut v = h;
            v.resize(8 - t.len(), 0);
            v.extend(t);
            v
        }
    };
    // Longest run of zeros (length >= 2), first wins.
    let (mut best, mut best_len, mut i) = (usize::MAX, 0, 0);
    while i < 8 {
        if all[i] == 0 {
            let start = i;
            while i < 8 && all[i] == 0 {
                i += 1;
            }
            if i - start > best_len && i - start >= 2 {
                (best, best_len) = (start, i - start);
            }
        } else {
            i += 1;
        }
    }
    let hex = |r: &[u16]| {
        r.iter()
            .map(|g| format!("{g:x}"))
            .collect::<Vec<_>>()
            .join(":")
    };
    Some(if best == usize::MAX {
        hex(&all)
    } else {
        format!("{}::{}", hex(&all[..best]), hex(&all[best + best_len..]))
    })
}
