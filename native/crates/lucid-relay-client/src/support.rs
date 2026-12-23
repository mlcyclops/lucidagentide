//! Shared transport and clock seams (no TS original): the TS code uses global `fetch` and `Date.now`.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

use crate::fanout_host::RelayControlMessage;
use crate::frames::Frame;

/// A transport's open handler.
pub type OpenHandler = Box<dyn Fn()>;

/// A transport's inbound frame handler: the frame and the sender's peer id.
pub type FrameHandler = Box<dyn Fn(Frame, u32)>;

/// A transport's close handler: the reason and whether a retry is coming.
pub type CloseHandler = Box<dyn Fn(&str, bool)>;

/// A transport's relay control handler.
pub type ControlHandler = Box<dyn Fn(RelayControlMessage)>;

/// A debug sink.
pub type LogSink = Box<dyn Fn(&str)>;

/// Epoch milliseconds.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The wall clock.
pub fn system_clock() -> Clock {
    Arc::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            // Saturate instead of wrapping: i64 milliseconds outlast any real wall clock.
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    })
}

/// One outgoing HTTP request handed to a [`Fetch`] implementation. `Debug` prints header names
/// only (`authorization` carries a bearer token) and no body.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct HttpRequest {
    /// HTTP verb, uppercase (`GET`, `POST`, ...).
    pub method: String,
    /// Absolute URL including any query string.
    pub url: String,
    /// Names lowercase.
    pub headers: Vec<(String, String)>,
    /// Request body, `None` for a bodiless request.
    pub body: Option<String>,
    /// Abort the request after this many milliseconds; `None` waits indefinitely.
    pub timeout_ms: Option<u64>,
    /// Stop reading and fail the request once the response body passes this many bytes; `None` reads it all.
    pub max_body_bytes: Option<usize>,
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &names)
            .field("timeout_ms", &self.timeout_ms)
            .field("max_body_bytes", &self.max_body_bytes)
            .finish_non_exhaustive()
    }
}

impl HttpRequest {
    /// A bodiless `GET` of `url` with no headers and no timeout.
    #[must_use]
    pub fn get(url: &str) -> Self {
        Self {
            method: "GET".into(),
            url: url.into(),
            ..Self::default()
        }
    }
}

/// The response a [`Fetch`] implementation returns for a completed request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Names lowercase.
    pub headers: Vec<(String, String)>,
    /// The full response body as text.
    pub body: String,
}

impl HttpResponse {
    /// JS `Response.ok`: the status is in `200..=299`.
    #[must_use]
    pub fn ok(&self) -> bool {
        (200..=299).contains(&self.status)
    }

    /// The first header named `name`, compared ASCII case-insensitively.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Blocking HTTP seam. `Err` is a transport failure (the TS fetch rejection).
pub trait Fetch {
    /// Send `req` and wait for the whole response, reading no more than [`HttpRequest::max_body_bytes`].
    ///
    /// # Errors
    ///
    /// Returns the failure text when the request never produced a response (DNS, connect, timeout),
    /// where the TS `fetch` promise rejects, or when the body passes the request's limit. HTTP error statuses are `Ok`.
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String>;
}

/// JS `encodeURIComponent`: everything except `A-Za-z0-9 - _ . ! ~ * ' ( )` is percent-encoded as UTF-8.
pub(crate) fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            write!(out, "%{b:02X}").expect("writing to a String cannot fail");
        }
    }
    out
}

/// `Math.random().toString(36).slice(2)`-like token: 11 random base36 characters.
pub(crate) fn random_base36(len: usize) -> String {
    let mut buf = vec![0u8; len];
    // A failing OS RNG is unrecoverable for a boundary token; fall back to the clock rather than panic.
    if getrandom::getrandom(&mut buf).is_err() {
        let t = system_clock()();
        for (i, b) in buf.iter_mut().enumerate() {
            // Keep only the low byte, as the original `as u8` truncation did.
            *b = u8::try_from((t >> (i % 8)) & 0xff).expect("masked to one byte");
        }
    }
    buf.iter()
        .map(|b| char::from_digit(u32::from(*b) % 36, 36).unwrap_or('0'))
        .collect()
}

/// A JS number as a JSON value: integral values print without a fraction, as `JSON.stringify` does.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "f is integral and below 2^53 here, so the f64 to i64 cast is exact; no TryFrom exists for floats"
)]
pub(crate) fn js_number(f: f64) -> serde_json::Value {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
        serde_json::Value::from(f as i64)
    } else {
        serde_json::Number::from_f64(f).map_or(serde_json::Value::Null, serde_json::Value::Number)
    }
}

/// JS `atob` (forgiving-base64): ASCII whitespace ignored, up to two trailing `=` dropped when the length
/// is a multiple of four, no padding required otherwise, leftover bits ignored. `None` where `atob` throws.
pub(crate) fn atob(s: &str) -> Option<Vec<u8>> {
    let mut chars: Vec<u8> = Vec::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r') {
            continue;
        }
        chars.push(u8::try_from(c).ok()?);
    }
    if chars.len().is_multiple_of(4) {
        for _ in 0..2 {
            if chars.last() == Some(&b'=') {
                chars.pop();
            }
        }
    }
    if chars.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(chars.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in chars {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            // `acc` held `bits + 8` significant bits before the subtraction, so one byte remains.
            out.push(u8::try_from(acc >> bits).expect("at most 8 bits above the kept bits"));
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// JS `new Date(ms).toISOString()`; `None` where JS throws a `RangeError` (beyond +-8.64e15 ms).
pub(crate) fn iso_from_ms(ms: i64) -> Option<String> {
    if ms.unsigned_abs() > 8_640_000_000_000_000 {
        return None;
    }
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut yr = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        yr += 1;
    }
    let year = match yr {
        0..=9999 => format!("{yr:04}"),
        _ if yr < 0 => format!("-{:06}", -yr),
        _ => format!("+{yr:06}"),
    };
    let (hour, minute, sec, milli) = (
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000,
    );
    Some(format!(
        "{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{sec:02}.{milli:03}Z"
    ))
}

/// JS `\s` and `trim` whitespace.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\x0b' | '\x0c' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// JS `String.prototype.trim`: its whitespace set differs from Rust's (it has U+FEFF, lacks U+0085).
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// JS `Number(string)`: empty is 0, `0x`/`0o`/`0b` prefixes, `Infinity`, anything else unparsable is NaN.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "JS rounds a prefixed integer literal to the nearest double, exactly what the u64 to f64 cast does"
)]
pub(crate) fn js_number_from_str(s: &str) -> f64 {
    let s = js_trim(s);
    if s.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return u64::from_str_radix(rest, radix).map_or(f64::NAN, |n| n as f64);
        }
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if s.chars()
        .any(|c| !(c.is_ascii_digit() || "+-.eE".contains(c)))
    {
        return f64::NAN;
    }
    s.parse().unwrap_or(f64::NAN)
}

/// A rate limit: `capacity` tokens, refilled at `per_second`.
pub(crate) struct Bucket {
    tokens: f64,
    capacity: f64,
    per_second: f64,
    last_ms: i64,
    refused: bool,
}

/// What [`Bucket::take`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Take {
    Granted,
    /// Refused; `first` since the last grant.
    Refused {
        first: bool,
    },
}

impl Bucket {
    pub(crate) fn new(capacity: f64, per_second: f64, now_ms: i64) -> Self {
        Self {
            tokens: capacity,
            capacity,
            per_second,
            last_ms: now_ms,
            refused: false,
        }
    }

    pub(crate) fn take(&mut self, cost: f64, now_ms: i64) -> Take {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "an elapsed time loses nothing that matters to a rate limit"
        )]
        let elapsed = now_ms.saturating_sub(self.last_ms).max(0) as f64;
        self.last_ms = now_ms;
        self.tokens = (self.tokens + elapsed / 1000.0 * self.per_second).min(self.capacity);
        if self.tokens >= cost {
            self.tokens -= cost;
            self.refused = false;
            return Take::Granted;
        }
        let first = !std::mem::replace(&mut self.refused, true);
        Take::Refused { first }
    }
}

/// Stands for a secret, body or free text in a hand-written `Debug`: the byte length only.
pub(crate) struct Redacted<'a>(pub(crate) &'a str);

impl std::fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

/// JS `s.replace(/\s+/g, " ").trim()`.
pub(crate) fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split(is_js_space).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// JS `s.length`: UTF-16 code units.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// JS `s.slice(0, units)`. A cut inside a surrogate pair leaves a lone surrogate in JS, which a Rust
/// string cannot hold: it becomes U+FFFD, what the renderer shows for it.
pub(crate) fn utf16_prefix(s: &str, units: usize) -> Cow<'_, str> {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        let next = used + c.len_utf16();
        if next > units {
            return if used < units {
                Cow::Owned(format!("{}\u{fffd}", &s[..i]))
            } else {
                Cow::Borrowed(&s[..i])
            };
        }
        used = next;
    }
    Cow::Borrowed(s)
}
