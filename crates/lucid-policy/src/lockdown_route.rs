// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/lockdown_route.ts: the one CUI-lockdown routing predicate.

use crate::jsutil::{js_trim, utf16_head};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub struct EnclaveProviderRef {
    pub omp_provider: String,
    pub enabled: bool,
    pub enclave: Option<bool>,
    pub base_url: Option<String>,
}

pub const LOCKDOWN_LABEL: &str = "CUI lockdown";
pub const LOCKDOWN_DETAIL: &str = "Only AskSage (CUI-authorized) and local DGX enclave services";
pub const LOCKDOWN_NO_ROUTE_ERROR: &str = "CUI lockdown is ON but no allowed model is available. Add your AskSage API key in Settings (the CUI-authorized gov gateway), or enable a Local Provider marked as a DGX enclave host, or turn lockdown off.";
pub const LOCKDOWN_SWITCH_FAILED_ERROR: &str =
    "Could not switch to an AskSage or DGX enclave model for CUI lockdown.";

pub fn is_asksage_routed(value: &str) -> bool {
    let seg = value.split('/').next().unwrap_or(value);
    seg.len() >= 7 && seg.as_bytes()[..7].eq_ignore_ascii_case(b"asksage")
}

pub fn enclave_provider_set(
    providers: Option<&[EnclaveProviderRef]>,
    managed_locked: bool,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if managed_locked {
        return out;
    }
    for p in providers.unwrap_or(&[]) {
        if p.enabled && p.enclave == Some(true) && !p.omp_provider.is_empty() {
            out.insert(p.omp_provider.to_lowercase());
        }
    }
    out
}

pub fn is_lockdown_routable(value: &str, enclave_providers: &BTreeSet<String>) -> bool {
    if value.is_empty() {
        return false;
    }
    if is_asksage_routed(value) {
        return true;
    }
    match value.find('/') {
        Some(i) if i > 0 => enclave_providers.contains(&value[..i].to_lowercase()),
        _ => false,
    }
}

#[derive(Debug, Clone)]
pub struct LockdownToggleInput {
    pub enable: bool,
    pub asksage_configured: bool,
    pub providers: Option<Vec<EnclaveProviderRef>>,
    pub managed_locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LockdownToggleDecision {
    pub ok: bool,
    pub reason: Option<String>,
}

pub fn lockdown_toggle_decision(input: LockdownToggleInput) -> LockdownToggleDecision {
    if !input.enable
        || input.asksage_configured
        || !enclave_provider_set(input.providers.as_deref(), input.managed_locked).is_empty()
    {
        return LockdownToggleDecision {
            ok: true,
            reason: None,
        };
    }
    LockdownToggleDecision {
        ok: false,
        reason: Some(if input.managed_locked {
            "Your organization's lockdown is AskSage-only: add your AskSage API key (AskSage gov gateway card). DGX enclave Local Providers do not satisfy an org-managed lock."
        } else {
            "CUI lockdown needs an allowed model route first: add your AskSage API key (AskSage gov gateway card), or mark an enabled Local Provider as a DGX enclave host. Without one every turn would be refused."
        }.to_string()),
    }
}

// ---- hosts ------------------------------------------------------------------------------------

/// Lowercase hostname of an http(s) URL with IPv6 brackets stripped, or None.
pub fn http_host(url: Option<&str>) -> Option<String> {
    let (scheme, host) = url_scheme_host(js_trim(url.unwrap_or("")))?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let h = strip_brackets(&host.to_lowercase());
    (!h.is_empty()).then_some(h)
}

pub(crate) fn strip_brackets(h: &str) -> String {
    let h = h.strip_prefix('[').unwrap_or(h);
    h.strip_suffix(']').unwrap_or(h).to_string()
}

pub fn is_loopback_host(host: &str) -> bool {
    let h = strip_brackets(&host.to_lowercase());
    if h == "localhost" || h.ends_with(".localhost") || h == "::1" {
        return true;
    }
    let p: Vec<&str> = h.split('.').collect();
    p.len() == 4
        && p[0] == "127"
        && p[1..]
            .iter()
            .all(|s| (1..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
}

pub fn enclave_host_set(
    providers: Option<&[EnclaveProviderRef]>,
    managed_locked: bool,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if managed_locked {
        return out;
    }
    for p in providers.unwrap_or(&[]) {
        if !p.enabled || p.enclave != Some(true) {
            continue;
        }
        if let Some(h) = http_host(p.base_url.as_deref()) {
            out.insert(h);
        }
    }
    out
}

pub fn lockdown_egress_exempt(target: Option<&str>, enclave_hosts: &BTreeSet<String>) -> bool {
    let Some(t) = target.filter(|t| !t.is_empty()) else {
        return false;
    };
    let b = t.as_bytes();
    let has_scheme = (b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"http://"))
        || (b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://"));
    if !has_scheme {
        return false;
    }
    match http_host(Some(t)) {
        Some(h) => is_loopback_host(&h) || enclave_hosts.contains(&h),
        None => false,
    }
}

// ---- voice ------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceKind {
    Tts,
    Stt,
    Music,
}

impl VoiceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tts => "tts",
            Self::Stt => "stt",
            Self::Music => "music",
        }
    }
}

impl std::str::FromStr for VoiceKind {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "tts" => Ok(Self::Tts),
            "stt" => Ok(Self::Stt),
            "music" => Ok(Self::Music),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceVerdict {
    pub allowed: bool,
    pub reason: String,
}

pub fn lockdown_voice_verdict(
    locked: bool,
    kind: VoiceKind,
    engine: &str,
    url: Option<&str>,
    enclave_hosts: &BTreeSet<String>,
) -> VoiceVerdict {
    let ok = VoiceVerdict {
        allowed: true,
        reason: String::new(),
    };
    if !locked {
        return ok;
    }
    let cloud = match engine {
        "elevenlabs" => Some("ElevenLabs"),
        "openai-tts" => Some("OpenAI TTS"),
        _ => None,
    };
    let fallback = match kind {
        VoiceKind::Stt => "Switch speech-to-text to offline Whisper (Settings \u{2192} Voice).",
        VoiceKind::Music => {
            "Music generation has no local engine, so it is off while the lockdown is on."
        }
        VoiceKind::Tts => {
            "Switch read-aloud to Kokoro or your DGX dots.tts voice (Settings \u{2192} Voice)."
        }
    };
    if let Some(cloud) = cloud {
        let what = match kind {
            VoiceKind::Stt => "your audio",
            VoiceKind::Music => "this music prompt",
            VoiceKind::Tts => "this text",
        };
        return VoiceVerdict {
            allowed: false,
            reason: format!(
                "CUI lockdown: {cloud} is a cloud service that is not CUI-authorized, so {what} is not sent to it. {fallback}"
            ),
        };
    }
    let local = match engine {
        "local-tts" => "Kokoro",
        "dots-tts" => "dots.tts",
        "whisper" => "offline Whisper",
        "whistle" => "Whistle (in-process)",
        _ => {
            return VoiceVerdict {
                allowed: false,
                reason: format!(
                    "CUI lockdown: the speech engine \"{}\" is not recognized, so it is refused. {fallback}",
                    utf16_head(engine, 40)
                ),
            };
        }
    };
    if engine == "whistle" {
        return ok;
    }
    let h = http_host(url);
    if let Some(h) = &h
        && (is_loopback_host(h) || enclave_hosts.contains(h))
    {
        return ok;
    }
    VoiceVerdict {
        allowed: false,
        reason: format!(
            "CUI lockdown: the {local} endpoint {} is neither on this workstation nor a DGX enclave host, so it is refused. Point it at localhost or an SSH forward to the DGX.",
            h.as_deref().unwrap_or("(invalid URL)")
        ),
    }
}

// ---- WHATWG URL host extraction (replaces `new URL(x).hostname`, no dependency) ----------------

/// (lowercase scheme, hostname as `new URL(x).hostname` reports it), or None when `new URL(x)` throws.
/// Covers special and non-special schemes, userinfo, ports, IPv4 number forms, IPv6 and punycode.
/// Not covered: full UTS46 mapping/normalization of non-ASCII hosts (lowercase + punycode only).
pub(crate) fn url_scheme_host(input: &str) -> Option<(String, String)> {
    let cleaned: String = input
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let colon = cleaned.find(':')?;
    let scheme = &cleaned[..colon];
    let mut sc = scheme.chars();
    if !sc.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !sc.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let rest = &cleaned[colon + 1..];
    let special = matches!(
        scheme.as_str(),
        "http" | "https" | "ftp" | "ws" | "wss" | "file"
    );
    let auth: &str;
    if scheme == "file" {
        let slashes = rest
            .chars()
            .take(2)
            .filter(|c| *c == '/' || *c == '\\')
            .count();
        if slashes < 2 {
            return Some((scheme, String::new()));
        }
        let a = &rest[2..];
        auth = &a[..a.find(['/', '\\', '?', '#']).unwrap_or(a.len())];
        if auth.is_empty() {
            return Some((scheme, String::new()));
        }
    } else if special {
        let a = rest.trim_start_matches(['/', '\\']);
        auth = &a[..a.find(['/', '\\', '?', '#']).unwrap_or(a.len())];
    } else if let Some(a) = rest.strip_prefix("//") {
        auth = &a[..a.find(['/', '?', '#']).unwrap_or(a.len())];
    } else {
        return Some((scheme, String::new()));
    }
    let hostport = match auth.rfind('@') {
        Some(i) => &auth[i + 1..],
        None => auth,
    };
    let (host, port) = if hostport.starts_with('[') {
        let end = hostport.find(']')?;
        let after = &hostport[end + 1..];
        match after.strip_prefix(':') {
            Some(p) => (&hostport[..=end], p),
            None if after.is_empty() => (&hostport[..=end], ""),
            None => return None,
        }
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, p),
            None => (hostport, ""),
        }
    };
    let pv = port.trim_start_matches('0');
    if !port.bytes().all(|b| b.is_ascii_digit())
        || pv.len() > 5
        || pv.parse::<u32>().is_ok_and(|p| p > 65_535)
    {
        return None;
    }
    if scheme == "file" && !port.is_empty() {
        return None;
    }
    if host.is_empty() {
        return if special && scheme != "file" {
            None
        } else {
            Some((scheme, String::new()))
        };
    }
    let h = parse_host(host, special)?;
    let h = if scheme == "file" && h == "localhost" {
        String::new()
    } else {
        h
    };
    Some((scheme, h))
}

fn forbidden_host_cp(c: char) -> bool {
    matches!(
        c,
        '\0' | '\t'
            | '\n'
            | '\r'
            | ' '
            | '#'
            | '/'
            | ':'
            | '<'
            | '>'
            | '?'
            | '@'
            | '['
            | '\\'
            | ']'
            | '^'
            | '|'
    )
}

fn parse_host(h: &str, special: bool) -> Option<String> {
    if let Some(inner) = h.strip_prefix('[') {
        let inner = inner.strip_suffix(']')?;
        return Some(format!("[{}]", ipv6_serialize(&ipv6_parse(inner)?)));
    }
    if !special {
        if h.chars().any(forbidden_host_cp) {
            return None;
        }
        let mut o = String::new();
        for c in h.chars() {
            if (c as u32) <= 0x1f || (c as u32) >= 0x7f {
                let mut b = [0u8; 4];
                for x in c.encode_utf8(&mut b).bytes() {
                    o.push_str(&format!("%{x:02X}"));
                }
            } else {
                o.push(c);
            }
        }
        return Some(o);
    }
    let decoded = percent_decode(h);
    let ascii = domain_to_ascii(&decoded)?;
    if ascii
        .chars()
        .any(|c| forbidden_host_cp(c) || (c as u32) <= 0x1f || c == '%' || c == '\u{7f}')
    {
        return None;
    }
    if ends_in_number(&ascii) {
        return ipv4_parse(&ascii);
    }
    Some(ascii)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(x), Some(y)) = (
                (b[i + 1] as char).to_digit(16),
                (b[i + 2] as char).to_digit(16),
            )
        {
            o.push((x * 16 + y) as u8);
            i += 3;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Combining marks (general category M, common blocks): a label may not start with one.
fn is_combining(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x900..=0x903 | 0x93a..=0x94f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0x3099..=0x309a | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f)
}

/// Code points UTS46 (non-transitional, as WHATWG URL) disallows in a label.
fn disallowed_label_cp(c: char) -> bool {
    let u = c as u32;
    c == '\u{fffd}'
        || c.is_control()
        || matches!(u, 0x200c | 0x200d | 0x200e | 0x200f | 0x202a..=0x202e | 0x2060..=0x206f | 0xfeff | 0xe000..=0xf8ff | 0xfff0..=0xfffb | 0xfffe | 0xffff)
        || (u & 0xfffe) == 0xfffe
        || u >= 0xf0000
        || (0xfdd0..=0xfdef).contains(&u)
}

/// RFC 3492 decode; None on any malformed or overflowing input.
fn punycode_decode(input: &str) -> Option<Vec<char>> {
    const BASE: u32 = 36;
    let (basic, ext) = match input.rfind('-') {
        Some(i) => (&input[..i], &input[i + 1..]),
        None => ("", input),
    };
    if !basic.is_ascii() {
        return None;
    }
    let mut out: Vec<char> = basic.chars().collect();
    let (mut n, mut i, mut bias) = (128u32, 0u32, 72u32);
    let mut it = ext.bytes().peekable();
    while it.peek().is_some() {
        let oldi = i;
        let mut w = 1u32;
        let mut k = BASE;
        loop {
            let d = match it.next()? {
                b @ b'a'..=b'z' => (b - b'a') as u32,
                b @ b'A'..=b'Z' => (b - b'A') as u32,
                b @ b'0'..=b'9' => (b - b'0') as u32 + 26,
                _ => return None,
            };
            i = i.checked_add(d.checked_mul(w)?)?;
            let t = if k <= bias {
                1
            } else if k >= bias + 26 {
                26
            } else {
                k - bias
            };
            if d < t {
                break;
            }
            w = w.checked_mul(BASE - t)?;
            k += BASE;
        }
        let len = out.len() as u32 + 1;
        let mut d = if oldi == 0 {
            (i - oldi) / 700
        } else {
            (i - oldi) / 2
        };
        d += d / len;
        let mut k2 = 0;
        while d > 455 {
            d /= BASE - 1;
            k2 += BASE;
        }
        bias = k2 + (BASE * d) / (d + 38);
        n = n.checked_add(i / len)?;
        i %= len;
        out.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(out)
}

/// An ASCII `xn--` label must be valid punycode that decodes to a non-ASCII, allowed label.
fn valid_ace_label(l: &str) -> bool {
    let Some(rest) = l.strip_prefix("xn--") else {
        return true;
    };
    match punycode_decode(rest) {
        Some(d) => {
            !d.is_empty()
                && !d.iter().all(char::is_ascii)
                && !d.iter().copied().any(disallowed_label_cp)
                && !is_combining(d[0])
        }
        None => false,
    }
}

fn domain_to_ascii(s: &str) -> Option<String> {
    let lower = s.to_lowercase();
    if lower.is_empty() {
        return None;
    }
    let mut labels: Vec<String> = Vec::new();
    for l in lower.split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']) {
        if l.is_ascii() {
            if !valid_ace_label(l) {
                return None;
            }
            labels.push(l.to_string());
        } else {
            if l.chars().any(disallowed_label_cp) || l.chars().next().is_some_and(is_combining) {
                return None;
            }
            labels.push(format!("xn--{}", punycode(l)?));
        }
    }
    let out = labels.join(".");
    (!out.is_empty()).then_some(out)
}

fn punycode(input: &str) -> Option<String> {
    const BASE: u32 = 36;
    let cps: Vec<u32> = input.chars().map(|c| c as u32).collect();
    let mut out: String = input.chars().filter(|c| c.is_ascii()).collect();
    let b = out.len() as u32;
    let mut h = b;
    if b > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias) = (128u32, 0u32, 72u32);
    let digit = |d: u32| {
        (if d < 26 {
            b'a' + d as u8
        } else {
            b'0' + (d - 26) as u8
        }) as char
    };
    while (h as usize) < cps.len() {
        let m = *cps.iter().filter(|c| **c >= n).min().unwrap();
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;
        for &c in &cps {
            if c < n {
                delta += 1;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        1
                    } else if k >= bias + 26 {
                        26
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.push(digit(q));
                // adapt
                let mut d = if h == b { delta / 700 } else { delta / 2 };
                d += d / (h + 1);
                let mut k2 = 0;
                while d > 455 {
                    d /= BASE - 1;
                    k2 += BASE;
                }
                bias = k2 + (BASE * d) / (d + 38);
                delta = 0;
                h += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n += 1;
    }
    Some(out)
}

fn ipv4_number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = if let Some(d) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (d, 16)
    } else if s.len() >= 2 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    let mut v: u64 = 0;
    for c in digits.chars() {
        v = v
            .saturating_mul(radix as u64)
            .saturating_add(c.to_digit(radix)? as u64);
    }
    Some(v)
}

fn ends_in_number(h: &str) -> bool {
    let mut parts: Vec<&str> = h.split('.').collect();
    if parts.last() == Some(&"") {
        if parts.len() == 1 {
            return false;
        }
        parts.pop();
    }
    let last = parts.last().copied().unwrap_or("");
    (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit())) || ipv4_number(last).is_some()
}

fn ipv4_parse(h: &str) -> Option<String> {
    let mut parts: Vec<&str> = h.split('.').collect();
    if parts.last() == Some(&"") && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return None;
    }
    let nums: Vec<u64> = parts
        .iter()
        .map(|p| ipv4_number(p))
        .collect::<Option<_>>()?;
    let (last, init) = nums.split_last()?;
    if init.iter().any(|n| *n > 255) || *last >= 256u64.pow(5 - nums.len() as u32) {
        return None;
    }
    let mut v = *last;
    for (i, n) in init.iter().enumerate() {
        v += n * 256u64.pow(3 - i as u32);
    }
    Some(format!(
        "{}.{}.{}.{}",
        v >> 24,
        (v >> 16) & 255,
        (v >> 8) & 255,
        v & 255
    ))
}

fn ipv6_parse(s: &str) -> Option<[u16; 8]> {
    let c: Vec<char> = s.chars().collect();
    let mut addr = [0u16; 8];
    let (mut piece, mut compress, mut p) = (0usize, None::<usize>, 0usize);
    if c.first() == Some(&':') {
        if c.get(1) != Some(&':') {
            return None;
        }
        p = 2;
        piece = 1;
        compress = Some(1);
    }
    while p < c.len() {
        if piece == 8 {
            return None;
        }
        if c[p] == ':' {
            if compress.is_some() {
                return None;
            }
            p += 1;
            piece += 1;
            compress = Some(piece);
            continue;
        }
        let (mut value, mut len) = (0u32, 0);
        while len < 4 && p < c.len() && c[p].is_ascii_hexdigit() {
            value = value * 16 + c[p].to_digit(16)?;
            p += 1;
            len += 1;
        }
        if p < c.len() && c[p] == '.' {
            if len == 0 {
                return None;
            }
            p -= len;
            if piece > 6 {
                return None;
            }
            let mut seen = 0;
            while p < c.len() {
                let mut v4 = None;
                if seen > 0 {
                    if c[p] == '.' && seen < 4 {
                        p += 1;
                    } else {
                        return None;
                    }
                }
                if p >= c.len() || !c[p].is_ascii_digit() {
                    return None;
                }
                while p < c.len() && c[p].is_ascii_digit() {
                    let n = c[p].to_digit(10)?;
                    v4 = match v4 {
                        None => Some(n),
                        Some(0) => return None,
                        Some(x) => Some(x * 10 + n),
                    };
                    if v4? > 255 {
                        return None;
                    }
                    p += 1;
                }
                addr[piece] = (addr[piece] as u32 * 0x100 + v4?) as u16;
                seen += 1;
                if seen == 2 || seen == 4 {
                    piece += 1;
                }
            }
            if seen != 4 {
                return None;
            }
            break;
        } else if p < c.len() && c[p] == ':' {
            p += 1;
            if p >= c.len() {
                return None;
            }
        } else if p < c.len() {
            return None;
        }
        addr[piece] = value as u16;
        piece += 1;
    }
    if let Some(cmp) = compress {
        let mut swaps = piece - cmp;
        piece = 7;
        while piece != 0 && swaps > 0 {
            addr.swap(piece, cmp + swaps - 1);
            piece -= 1;
            swaps -= 1;
        }
    } else if piece != 8 {
        return None;
    }
    Some(addr)
}

fn ipv6_serialize(a: &[u16; 8]) -> String {
    let (mut best, mut best_len, mut i) = (None, 1usize, 0usize);
    while i < 8 {
        if a[i] == 0 {
            let start = i;
            while i < 8 && a[i] == 0 {
                i += 1;
            }
            if i - start > best_len {
                best = Some(start);
                best_len = i - start;
            }
        } else {
            i += 1;
        }
    }
    let mut o = String::new();
    let mut ignore0 = false;
    for (i, v) in a.iter().enumerate() {
        if ignore0 && *v == 0 {
            continue;
        }
        ignore0 = false;
        if best == Some(i) {
            o.push_str(if i == 0 { "::" } else { ":" });
            ignore0 = true;
            continue;
        }
        o.push_str(&format!("{v:x}"));
        if i != 7 {
            o.push(':');
        }
    }
    o
}
