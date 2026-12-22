//! Fetch one public web page as text, fail-closed. Resolver and transport are injected.

use regex::Regex;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Limits applied to every fetch unless overridden.
pub struct UrlFetchDefaults {
    /// Largest body read, in bytes.
    pub max_bytes: usize,
    /// Whole-fetch deadline, in milliseconds.
    pub timeout_ms: u64,
    /// Redirects followed before refusing.
    pub redirects: u32,
}

/// The default fetch limits.
pub const URL_FETCH_DEFAULTS: UrlFetchDefaults = UrlFetchDefaults {
    max_bytes: 2 * 1024 * 1024,
    timeout_ms: 15_000,
    redirects: 3,
};

/// Per-call overrides of [`URL_FETCH_DEFAULTS`].
#[derive(Debug, Clone, Default)]
pub struct SafeFetchOptions {
    /// Default: `URL_FETCH_DEFAULTS.max_bytes`.
    pub max_bytes: Option<usize>,
    /// Default: `URL_FETCH_DEFAULTS.timeout_ms`.
    pub timeout_ms: Option<u64>,
}

/// Outcome of a fetch: a page, or a one-line refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a fetch either yields a page or is refused; callers match both arms exhaustively, as in the TS union"
)]
pub enum SafeFetchResult {
    /// The page was fetched.
    Page {
        /// Readable text of the page.
        text: String,
        /// Page title, or host and path when it has none.
        title: String,
        /// Address after redirects.
        final_url: String,
    },
    /// The page was not fetched.
    Refused {
        /// One-line reason.
        reason: String,
    },
}

/// Text and title extracted from HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlText {
    /// Readable text.
    pub text: String,
    /// Document title, empty when absent.
    pub title: String,
}

/// Every address `host` resolves to; `Err` means the lookup failed.
pub trait Resolver {
    /// Resolves `host` to its addresses.
    ///
    /// # Errors
    /// A message when the lookup fails.
    fn resolve(&self, host: &str) -> Result<Vec<String>, String>;
}

/// One GET. `headers` are (lowercase name, value) pairs and include `host`, `accept`, `user-agent`.
#[derive(Debug, Clone)]
pub struct Request {
    /// Request headers.
    pub headers: Vec<(String, String)>,
    /// TLS server name and certificate name to verify (the real host); `None` for http and IP literals.
    pub tls_server_name: Option<String>,
    /// The whole fetch is over at this instant; a transport must give up by then.
    pub deadline: Instant,
}

/// Response header names are lowercase. `body` yields chunks; an `Err` is a read failure (the fetch is refused).
pub struct Response {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: Vec<(String, String)>,
    /// Body chunks, or the transport's read error.
    pub body: Box<dyn Iterator<Item = Result<Vec<u8>, String>>>,
}

impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// Invariants a real transport MUST honor: never follow redirects (TS `redirect: "manual"`),
/// never use a proxy, connect only to the pinned IP in the URL, verify the certificate against
/// `tls_server_name`, return lowercase header names, and use `Request::deadline` as the socket timeout.
pub trait Transport {
    /// Performs one GET of `url`.
    ///
    /// # Errors
    /// A message when the request cannot be completed.
    fn get(&self, url: &str, req: &Request) -> Result<Response, String>;
}

// ---- addresses ----

/// Group counts are tiny; saturating keeps the arithmetic total.
fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn parse_v4(s: &str) -> Option<[u32; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u32; 4];
    for (o, p) in out.iter_mut().zip(&parts) {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *o = p.parse().ok()?;
        if *o > 255 {
            return None;
        }
    }
    Some(out)
}

/// Eight 16-bit groups, or `None`. Accepts brackets, a zone suffix and an embedded IPv4 tail.
fn parse_v6(raw: &str) -> Option<[u32; 8]> {
    let mut s = raw.to_lowercase();
    if s.starts_with('[') && s.ends_with(']') {
        s = s[1..s.len() - 1].to_string();
    }
    if let Some(z) = s.find('%') {
        s.truncate(z);
    }
    if !s.contains(':') {
        return None;
    }
    if s.contains('.') {
        let cut = s.rfind(':')?;
        let v4 = parse_v4(&s[cut + 1..])?;
        s = format!(
            "{}{:x}:{:x}",
            &s[..=cut],
            (v4[0] << 8) | v4[1],
            (v4[2] << 8) | v4[3]
        );
    }
    let halves: Vec<&str> = s.split("::").collect();
    if halves.len() > 2 {
        return None;
    }
    let groups = |h: &str| -> Vec<String> {
        if h.is_empty() {
            Vec::new()
        } else {
            h.split(':').map(str::to_string).collect()
        }
    };
    let head = groups(halves[0]);
    let tail = if halves.len() == 2 {
        groups(halves[1])
    } else {
        Vec::new()
    };
    let fill = if halves.len() == 2 {
        8 - to_i64(head.len()) - to_i64(tail.len())
    } else {
        0
    };
    if if halves.len() == 2 {
        fill < 1
    } else {
        head.len() != 8
    } {
        return None;
    }
    let mut all = head;
    all.extend(std::iter::repeat_n(
        "0".to_string(),
        usize::try_from(fill).unwrap_or(0),
    ));
    all.extend(tail);
    let mut out = [0u32; 8];
    for (o, g) in out.iter_mut().zip(&all) {
        if g.is_empty() || g.len() > 4 || !g.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        *o = u32::from_str_radix(g, 16).ok()?;
    }
    Some(out)
}

fn v4_reason(o: &[u32; 4]) -> Option<&'static str> {
    let [a, b, c, _] = *o;
    if a == 0 {
        return Some("an unspecified address");
    }
    if a == 127 {
        return Some("a loopback address");
    }
    if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        return Some("a private network address");
    }
    if a == 169 && b == 254 {
        return Some("a link-local address");
    }
    if a == 100 && (64..=127).contains(&b) {
        return Some("a carrier-grade NAT address");
    }
    if (224..=239).contains(&a) {
        return Some("a multicast address");
    }
    if a >= 240 {
        return Some("a reserved address");
    }
    if (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
    {
        return Some("a reserved address");
    }
    None
}

fn v4_of(hi: u32, lo: u32) -> [u32; 4] {
    [hi >> 8, hi & 0xff, lo >> 8, lo & 0xff]
}

fn v6_reason(g: &[u32; 8]) -> Option<&'static str> {
    let [g0, g1, g2, g3, g4, g5, g6, g7] = *g;
    let zero_to = |n: usize| g[..n].iter().all(|&x| x == 0);
    if zero_to(8) {
        return Some("an unspecified address");
    }
    if zero_to(7) && g7 == 1 {
        return Some("a loopback address");
    }
    if zero_to(5) && g5 == 0xffff {
        return v4_reason(&v4_of(g6, g7)); // IPv4-mapped
    }
    if zero_to(6) {
        return Some("a reserved address"); // IPv4-compatible (deprecated)
    }
    if g0 == 0x64 && g1 == 0xff9b && g2 == 0 && g3 == 0 && g4 == 0 && g5 == 0 {
        return v4_reason(&v4_of(g6, g7)); // NAT64
    }
    if g0 == 0x2002 {
        return v4_reason(&v4_of(g1, g2)); // 6to4
    }
    if (g0 & 0xfe00) == 0xfc00 {
        return Some("a private network address");
    }
    if (g0 & 0xffc0) == 0xfe80 {
        return Some("a link-local address");
    }
    if (g0 & 0xffc0) == 0xfec0 {
        return Some("a site-local address");
    }
    if (g0 & 0xff00) == 0xff00 {
        return Some("a multicast address");
    }
    if g0 == 0x2001 && (g1 == 0 || g1 == 0xdb8) {
        return Some("a reserved address"); // Teredo, documentation
    }
    if g0 == 0x100 && g1 == 0 && g2 == 0 && g3 == 0 {
        return Some("a reserved address"); // discard-only
    }
    None
}

/// Why an address may not be fetched ("a loopback address", ...), or `None` for a public one.
/// Anything that is not an IP address is refused too.
pub fn blocked_address(ip: &str) -> Option<&'static str> {
    if let Some(v4) = parse_v4(ip) {
        return v4_reason(&v4);
    }
    if let Some(v6) = parse_v6(ip) {
        return v6_reason(&v6);
    }
    Some("not an IP address")
}

// ---- HTML to text ----

/// JS `\s` (and `String.prototype.trim`): the ECMAScript `WhiteSpace` and `LineTerminator` set. Not Rust's
/// `char::is_whitespace` (that has U+0085 and lacks U+FEFF).
const JS_WS: &str = "\\t\\n\\x0b\\x0c\\r \\u{a0}\\u{1680}\\u{2000}-\\u{200a}\\u{2028}\\u{2029}\\u{202f}\\u{205f}\\u{3000}\\u{feff}";
/// JS `[^\S\n]`.
const JS_WS_NO_NL: &str = "\\t\\x0b\\x0c\\r \\u{a0}\\u{1680}\\u{2000}-\\u{200a}\\u{2028}\\u{2029}\\u{202f}\\u{205f}\\u{3000}\\u{feff}";

fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// ASCII case-insensitive literal for a pattern (JS `/i` without the `u` flag folds ASCII only here).
fn ci(word: &str) -> String {
    word.chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
            } else {
                c.to_string()
            }
        })
        .collect()
}

const WB: &str = "(?-u:\\b)";

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static pattern")
}

static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| re("&(#[xX][0-9a-fA-F]{1,6}|#[0-9]{1,7}|[a-zA-Z]{2,8});"));
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        "<{}{WB}[^>]*>([\\s\\S]*?)</{}[{JS_WS}]*>",
        ci("title"),
        ci("title")
    ))
});
static ANY_TAG: LazyLock<Regex> = LazyLock::new(|| re("<[^>]*>"));
static WS_RUN: LazyLock<Regex> = LazyLock::new(|| re(&format!("[{JS_WS}]+")));
static WS_RUN_NO_NL: LazyLock<Regex> = LazyLock::new(|| re(&format!("[{JS_WS_NO_NL}]+")));
static COMMENT: LazyLock<Regex> = LazyLock::new(|| re("<!--[\\s\\S]*?(?:-->|$)"));
static BLOCKS: LazyLock<Regex> = LazyLock::new(|| {
    let names = [
        "noscript", "script", "style", "template", "svg", "head", "title", "iframe", "object",
    ];
    let alts: Vec<String> = names
        .iter()
        .map(|n| format!("{}{WB}[\\s\\S]*?</{}[{JS_WS}]*>", ci(n), ci(n)))
        .collect();
    re(&format!("<(?:{})", alts.join("|")))
});
static OPEN_SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        "<(?:{}|{}){WB}[\\s\\S]*$",
        ci("script"),
        ci("style")
    ))
});
static BLOCK_TAG: LazyLock<Regex> = LazyLock::new(|| {
    let names = [
        "p",
        "div",
        "br",
        "li",
        "ul",
        "ol",
        "dl",
        "dt",
        "dd",
        "h[1-6]",
        "tr",
        "td",
        "th",
        "table",
        "section",
        "article",
        "header",
        "footer",
        "nav",
        "aside",
        "main",
        "blockquote",
        "pre",
        "hr",
        "figure",
        "figcaption",
    ];
    let alts: Vec<String> = names
        .iter()
        .map(|n| {
            if n.contains('[') {
                format!("{}{}", ci("h"), "[1-6]")
            } else {
                ci(n)
            }
        })
        .collect();
    re(&format!("</?(?:{}){WB}[^>]*>", alts.join("|")))
});
static NEWLINES: LazyLock<Regex> = LazyLock::new(|| re("\\n{3,}"));

fn named_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "copy" => "\u{a9}",
        "reg" => "\u{ae}",
        "trade" => "\u{2122}",
        "hellip" => "\u{2026}",
        "mdash" => "\u{2014}",
        "ndash" => "\u{2013}",
        "lsquo" => "\u{2018}",
        "rsquo" => "\u{2019}",
        "ldquo" => "\u{201c}",
        "rdquo" => "\u{201d}",
        "laquo" => "\u{ab}",
        "raquo" => "\u{bb}",
        "middot" => "\u{b7}",
        "bull" => "\u{2022}",
        "deg" => "\u{b0}",
        "times" => "\u{d7}",
        _ => return None,
    })
}

fn decode_entities(s: &str) -> String {
    ENTITY
        .replace_all(s, |c: &regex::Captures<'_>| {
            let body = &c[1];
            if let Some(num) = body.strip_prefix('#') {
                let n = if matches!(num.as_bytes()[0], b'x' | b'X') {
                    u32::from_str_radix(&num[1..], 16).unwrap_or(0)
                } else {
                    num.parse::<u32>().unwrap_or(0)
                };
                if n > 0 && n <= 0x0010_ffff && !(0xd800..=0xdfff).contains(&n) {
                    char::from_u32(n).map_or_else(|| "\u{fffd}".into(), String::from)
                } else {
                    "\u{fffd}".into()
                }
            } else {
                named_entity(&body.to_ascii_lowercase())
                    .map_or_else(|| c[0].to_string(), str::to_string)
            }
        })
        .into_owned()
}

/// Readable text and the title of an HTML page: comments, scripts, styles, the head and the title removed,
/// block tags become line breaks, every other tag is stripped, entities decoded, whitespace collapsed.
pub fn html_to_text(html: &str) -> HtmlText {
    let raw_title = TITLE
        .captures(html)
        .map_or("", |c| c.get(1).map_or("", |m| m.as_str()));
    let stripped = ANY_TAG.replace_all(raw_title, " ");
    let decoded = decode_entities(&stripped);
    let title = js_trim(&WS_RUN.replace_all(&decoded, " ")).to_string();
    let b = COMMENT.replace_all(html, " ");
    let b = BLOCKS.replace_all(&b, " ");
    let b = OPEN_SCRIPT.replace_all(&b, " ");
    let b = BLOCK_TAG.replace_all(&b, "\n");
    let b = ANY_TAG.replace_all(&b, " ");
    let decoded = decode_entities(&b);
    let lines: Vec<String> = decoded
        .split('\n')
        .map(|l| js_trim(&WS_RUN_NO_NL.replace_all(l, " ")).to_string())
        .collect();
    let joined = lines.join("\n");
    let text = js_trim(&NEWLINES.replace_all(&joined, "\n\n")).to_string();
    HtmlText { text, title }
}

// ---- the fetch ----

enum Stop {
    /// A refusal with its reason.
    Refuse(String),
    /// The deadline passed.
    Timeout,
    /// An error from the transport.
    Failed(String),
}

fn refuse<T>(reason: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Refuse(reason.into()))
}

struct Checked {
    url: Url,
    address: String,
    literal: bool,
}

fn over(deadline: Instant) -> bool {
    Instant::now() >= deadline
}

/// Validate one URL from scratch: scheme, credentials, port, and every address its host resolves to.
fn check(raw: &str, resolver: &dyn Resolver, deadline: Instant) -> Result<Checked, Stop> {
    let Ok(url) = Url::parse(raw) else {
        return refuse("That is not a web address.");
    };
    if url.scheme() != "http" && url.scheme() != "https" {
        return refuse("Only http and https web pages can be fetched.");
    }
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return refuse("A web address with a user name or password in it is not fetched.");
    }
    if !matches!(url.port(), None | Some(80 | 443)) {
        return refuse("Only web pages on the standard ports (80 and 443) are fetched.");
    }
    let host = url.host_str().unwrap_or("").to_string();
    if host.is_empty() {
        return refuse("That web address has no host.");
    }
    let literal = parse_v4(&host).is_some() || host.starts_with('[');
    let addresses: Vec<String> = if literal {
        let h = host.strip_prefix('[').unwrap_or(&host);
        let h = h.strip_suffix(']').unwrap_or(h);
        vec![h.to_string()]
    } else {
        let r = resolver.resolve(&host);
        if over(deadline) {
            return Err(Stop::Timeout);
        }
        match r {
            Ok(a) => a,
            Err(_) => return refuse(format!("{host} could not be found.")),
        }
    };
    if addresses.is_empty() {
        return refuse(format!("{host} could not be found."));
    }
    for a in &addresses {
        if let Some(why) = blocked_address(a) {
            return refuse(format!(
                "{host} points to {why}, so it is not fetched. Only public web pages are."
            ));
        }
    }
    Ok(Checked {
        url,
        address: addresses[0].clone(),
        literal,
    })
}

/// The request URL: the checked address in place of the host name.
fn pinned(url: &Url, address: &str) -> Result<String, Stop> {
    let mut u = url.clone();
    let host = if address.contains(':') {
        format!("[{address}]")
    } else {
        address.to_string()
    };
    if u.set_host(Some(&host)).is_err() {
        return refuse("The page could not be fetched (invalid address).");
    }
    Ok(u.to_string())
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// The body, or `None` when it is larger than `max` (the stream is dropped at once).
fn read_capped(
    body: Box<dyn Iterator<Item = Result<Vec<u8>, String>>>,
    max: usize,
    deadline: Instant,
) -> Result<Option<Vec<u8>>, Stop> {
    let mut out = Vec::new();
    for chunk in body {
        if over(deadline) {
            return Err(Stop::Timeout);
        }
        let chunk = chunk.map_err(Stop::Failed)?;
        if out.len() + chunk.len() > max {
            return Ok(None);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(Some(out))
}

fn decode(bytes: &[u8], charset: Option<&str>) -> String {
    let enc = charset
        .and_then(|c| encoding_rs::Encoding::for_label_no_replacement(c.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    enc.decode_with_bom_removal(bytes).0.into_owned()
}

/// JS `/charset\s*=\s*"?([\w.:-]+)"?/` first match.
fn charset_of(t: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(i) = t[from..].find("charset") {
        let mut rest = t[from + i + 7..].trim_start_matches(is_js_ws);
        if let Some(r) = rest.strip_prefix('=') {
            rest = r.trim_start_matches(is_js_ws);
            rest = rest.strip_prefix('"').unwrap_or(rest);
            let n = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-')))
                .unwrap_or(rest.len());
            if n > 0 {
                return Some(&rest[..n]);
            }
        }
        from += i + 7;
    }
    None
}

/// JS `Number(n)`: every number is an f64, so sizes above 2^53 round, as they do in the TS.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "ported from JS numbers, which are f64"
)]
fn js_num(n: u64) -> f64 {
    n as f64
}

/// `usize` to a JS number; `usize` is never wider than `u64` on supported targets.
fn js_num_usize(n: usize) -> f64 {
    js_num(u64::try_from(n).unwrap_or(u64::MAX))
}

/// JS `Math.floor(x + 0.5)` as an integer: `as` saturates (negative and NaN give 0), which matches
/// the non-negative inputs here.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "saturating float to integer is the intended rounding; inputs are non-negative"
)]
fn round_half_up(x: f64) -> u64 {
    (x + 0.5).floor() as u64
}

fn mb(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{} MB", round_half_up(js_num_usize(n) / (1024.0 * 1024.0)))
    } else {
        format!("{} KB", round_half_up(js_num_usize(n) / 1024.0))
    }
}

fn run(
    url: &str,
    max_bytes: usize,
    deadline: Instant,
    resolver: &dyn Resolver,
    transport: &dyn Transport,
) -> Result<SafeFetchResult, Stop> {
    let mut current = url.to_string();
    let mut hop = 0;
    loop {
        let c = check(&current, resolver, deadline)?;
        let headers = vec![
            ("host".to_string(), host_with_port(&c.url)),
            (
                "accept".to_string(),
                "text/html, text/plain, text/markdown, application/json;q=0.9".to_string(),
            ),
            (
                "user-agent".to_string(),
                "LUCID-Knowledge-World/1 (grooming one page the user asked for)".to_string(),
            ),
        ];
        let tls_server_name = (c.url.scheme() == "https" && !c.literal)
            .then(|| c.url.host_str().unwrap_or("").to_string());
        let req = Request {
            headers,
            tls_server_name,
            deadline,
        };
        let res = match transport.get(&pinned(&c.url, &c.address)?, &req) {
            Ok(r) => r,
            Err(_) if over(deadline) => return Err(Stop::Timeout),
            Err(e) => return Err(Stop::Failed(e)),
        };
        if matches!(res.status, 301 | 302 | 303 | 307 | 308) {
            let location = header(&res.headers, "location")
                .filter(|l| !l.is_empty())
                .map(str::to_string);
            drop(res.body);
            let Some(location) = location else {
                return refuse("The page redirected without saying where.");
            };
            if hop >= URL_FETCH_DEFAULTS.redirects {
                return refuse(format!(
                    "The page redirected more than {} times.",
                    URL_FETCH_DEFAULTS.redirects
                ));
            }
            match c.url.join(&location) {
                Ok(u) => current = u.to_string(),
                Err(_) => return refuse("The page redirected to an address that is not valid."),
            }
            hop += 1;
            continue;
        }
        if !(200..300).contains(&res.status) {
            return refuse(format!("The page answered with status {}.", res.status));
        }
        let ty = header(&res.headers, "content-type")
            .unwrap_or("")
            .to_lowercase();
        let media = js_trim(ty.split(';').next().unwrap_or("")).to_string();
        if !matches!(
            media.as_str(),
            "text/html" | "text/plain" | "text/markdown" | "application/json"
        ) {
            let what = if media.is_empty() {
                "of an unknown type"
            } else {
                media.as_str()
            };
            return refuse(format!(
                "That page is {what}; only web pages, plain text, Markdown and JSON are read."
            ));
        }
        let declared = match header(&res.headers, "content-length") {
            None => Some(0.0),
            Some(h) if js_trim(h).is_empty() => Some(0.0),
            Some(h) => js_trim(h).parse::<f64>().ok().filter(|n| n.is_finite()),
        };
        if declared.is_some_and(|d| d > js_num_usize(max_bytes)) {
            return refuse(format!("That page is over the {} limit.", mb(max_bytes)));
        }
        let Some(bytes) = read_capped(res.body, max_bytes, deadline)? else {
            return refuse(format!("That page is over the {} limit.", mb(max_bytes)));
        };
        let raw = decode(&bytes, charset_of(&ty));
        return Ok(page(&c.url, &media, &raw));
    }
}

/// Builds the page result: HTML is converted to text, anything else is trimmed as is.
fn page(url: &Url, media: &str, raw: &str) -> SafeFetchResult {
    let path = url.path();
    let fallback = format!(
        "{}{}",
        host_with_port(url),
        if path == "/" { "" } else { path }
    );
    let final_url = url.to_string();
    if media == "text/html" {
        let h = html_to_text(raw);
        SafeFetchResult::Page {
            text: h.text,
            title: if h.title.is_empty() {
                fallback
            } else {
                h.title
            },
            final_url,
        }
    } else {
        let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
        SafeFetchResult::Page {
            text: js_trim(&unified).to_string(),
            title: fallback,
            final_url,
        }
    }
}

/// JS `URL.host`: the host, plus `:port` when the port is not the scheme default.
fn host_with_port(u: &Url) -> String {
    let h = u.host_str().unwrap_or("");
    match u.port() {
        Some(p) => format!("{h}:{p}"),
        None => h.to_string(),
    }
}

/// Fetch one public page as text. Never panics: every refusal and failure is a one-line reason.
pub fn safe_fetch_text(
    url: &str,
    options: &SafeFetchOptions,
    resolver: &dyn Resolver,
    transport: &dyn Transport,
) -> SafeFetchResult {
    let max_bytes = options.max_bytes.unwrap_or(URL_FETCH_DEFAULTS.max_bytes);
    let timeout_ms = options.timeout_ms.unwrap_or(URL_FETCH_DEFAULTS.timeout_ms);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let reason = match run(url, max_bytes, deadline, resolver, transport) {
        Ok(r) => return r,
        Err(Stop::Refuse(r)) => r,
        Err(Stop::Timeout) => format!(
            "The page did not answer within {} s.",
            round_half_up(js_num(timeout_ms) / 1000.0)
        ),
        Err(Stop::Failed(e)) => {
            let one: Vec<&str> = e.split(is_js_ws).filter(|w| !w.is_empty()).collect();
            let msg = js_trim(&one.join(" ")).to_string();
            let cut: String = take_utf16(&msg, 160);
            format!("The page could not be fetched ({cut}).")
        }
    };
    SafeFetchResult::Refused { reason }
}

/// JS `slice(0, n)` counts UTF-16 units; never splits a scalar here (a split surrogate would not be valid UTF-8).
fn take_utf16(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        used += c.len_utf16();
        if used > n {
            break;
        }
        out.push(c);
    }
    out
}
