// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/lockdown_route.ts`: the one CUI-lockdown routing predicate.

use crate::jsutil::{js_trim, utf16_head};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// A configured provider as seen by the lockdown routing checks.
#[derive(Debug, Clone, PartialEq)]
pub struct EnclaveProviderRef {
    /// omp provider id (model selector prefix).
    pub omp_provider: String,
    /// Whether the provider is enabled.
    pub enabled: bool,
    /// Marked as a DGX enclave host (`None` = unset).
    pub enclave: Option<bool>,
    /// Provider base URL.
    pub base_url: Option<String>,
}

/// Short UI label for the lockdown mode.
pub const LOCKDOWN_LABEL: &str = "CUI lockdown";
/// One-line description of what lockdown allows.
pub const LOCKDOWN_DETAIL: &str = "Only AskSage (CUI-authorized) and local DGX enclave services";
/// Error shown when lockdown is on and no allowed model exists.
pub const LOCKDOWN_NO_ROUTE_ERROR: &str = "CUI lockdown is ON but no allowed model is available. Add your AskSage API key in Settings (the CUI-authorized gov gateway), or enable a Local Provider marked as a DGX enclave host, or turn lockdown off.";
/// Error shown when switching to an allowed model fails.
pub const LOCKDOWN_SWITCH_FAILED_ERROR: &str =
    "Could not switch to an AskSage or DGX enclave model for CUI lockdown.";

/// True when the selector's provider segment starts with `asksage` (ASCII case-insensitive).
pub fn is_asksage_routed(value: &str) -> bool {
    let seg = value.split('/').next().unwrap_or(value);
    seg.len() >= 7 && seg.as_bytes()[..7].eq_ignore_ascii_case(b"asksage")
}

/// Lowercased provider ids of enabled enclave providers; empty under an org-managed lock.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS enclaveProviderSet"
)]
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

/// True when `value` may be used while lockdown is on.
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

/// Inputs for [`lockdown_toggle_decision`].
#[derive(Debug, Clone)]
pub struct LockdownToggleInput {
    /// True when turning lockdown on.
    pub enable: bool,
    /// Whether an `AskSage` key is configured.
    pub asksage_configured: bool,
    /// Configured providers.
    pub providers: Option<Vec<EnclaveProviderRef>>,
    /// Whether the lock is org-managed.
    pub managed_locked: bool,
}

/// Whether the toggle may proceed, with the refusal reason.
#[derive(Debug, Clone, PartialEq)]
pub struct LockdownToggleDecision {
    /// True when the toggle is allowed.
    pub ok: bool,
    /// Refusal reason when `ok` is false.
    pub reason: Option<String>,
}

/// Refuses turning lockdown on when no allowed model route exists.
#[expect(
    clippy::needless_pass_by_value,
    reason = "public signature takes the input object by value, like TS"
)]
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

/// True for `localhost`, `*.localhost`, `::1` and dotted `127.x.x.x`.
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

/// Hostnames of enabled enclave providers; empty under an org-managed lock.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS enclaveHostSet"
)]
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

/// True when an http(s) target is loopback or an enclave host, so lockdown egress allows it.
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

/// Voice service kind (closed TS union).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum VoiceKind {
    /// Text to speech.
    Tts,
    /// Speech to text.
    Stt,
    /// Music generation.
    Music,
}

impl VoiceKind {
    /// Wire string of this kind.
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

/// Whether a voice engine may run under lockdown, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceVerdict {
    /// True when the engine is allowed.
    pub allowed: bool,
    /// Human-readable reason.
    pub reason: String,
}

/// Decides whether a voice engine at `url` is allowed while lockdown is on.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS lockdownVoiceVerdict"
)]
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

/// What `new URL(x)` reports of an address.
pub(crate) struct UrlParts {
    /// Lowercase scheme.
    pub(crate) scheme: String,
    /// `hostname` (IPv6 in brackets).
    pub(crate) host: String,
    /// The port as written; `None` when absent. The URL API also hides a scheme's default port.
    pub(crate) port: Option<u16>,
}

/// (lowercase scheme, hostname), or None when `new URL(x)` throws.
pub(crate) fn url_scheme_host(input: &str) -> Option<(String, String)> {
    url_parts(input).map(|u| (u.scheme, u.host))
}

/// The parts of `new URL(input)`, or None when it throws.
/// Covers special and non-special schemes, userinfo, ports, IPv4 number forms, IPv6 and punycode.
/// Hostnames use the idna crate (WHATWG UTS46).
pub(crate) fn url_parts(input: &str) -> Option<UrlParts> {
    let parts = |scheme, host, port| Some(UrlParts { scheme, host, port });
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
            return parts(scheme, String::new(), None);
        }
        let a = &rest[2..];
        auth = &a[..a.find(['/', '\\', '?', '#']).unwrap_or(a.len())];
        if auth.is_empty() {
            return parts(scheme, String::new(), None);
        }
        // WHATWG file host state: a Windows drive letter ("C:" or "C|") is a path, not a host; any
        // other ':' or '@' in the host buffer is a failure (no userinfo, no port); only IPv6 may bracket.
        let b = auth.as_bytes();
        if b.len() == 2 && b[0].is_ascii_alphabetic() && (b[1] == b':' || b[1] == b'|') {
            return parts(scheme, String::new(), None);
        }
        if auth.starts_with('[') {
            if auth.find(']') != Some(auth.len() - 1) {
                return None;
            }
        } else if auth.contains([':', '@']) {
            return None;
        }
    } else if special {
        let a = rest.trim_start_matches(['/', '\\']);
        auth = &a[..a.find(['/', '\\', '?', '#']).unwrap_or(a.len())];
    } else if let Some(a) = rest.strip_prefix("//") {
        auth = &a[..a.find(['/', '?', '#']).unwrap_or(a.len())];
    } else {
        return parts(scheme, String::new(), None);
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
        return if (special && scheme != "file") || (!special && !auth.is_empty()) {
            None
        } else {
            parts(scheme, String::new(), None)
        };
    }
    let h = parse_host(host, special)?;
    let h = if scheme == "file" && h == "localhost" {
        String::new()
    } else {
        h
    };
    // Checked above: all digits and at most 65535 (or empty).
    parts(scheme, h, port.parse().ok())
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

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the WHATWG host parser special-scheme flag"
)]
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
            if u32::from(c) <= 0x1f || u32::from(c) >= 0x7f {
                let mut b = [0u8; 4];
                for x in c.encode_utf8(&mut b).bytes() {
                    let _ = write!(o, "%{x:02X}");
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
        .any(|c| forbidden_host_cp(c) || u32::from(c) <= 0x1f || c == '%' || c == '\u{7f}')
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
            && let (Some(x), Some(y)) = (hex_digit(b[i + 1]), hex_digit(b[i + 2]))
        {
            o.push(x * 16 + y);
            i += 3;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// One ASCII hex digit as its value (0..=15).
fn hex_digit(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// WHATWG domain to ASCII (`UTS46` non-transitional, `CheckBidi`, `CheckJoiners`, no `STD3` rules).
/// Delegated to the `idna` crate; any error fails closed.
fn domain_to_ascii(s: &str) -> Option<String> {
    let out = idna::domain_to_ascii_cow(s.as_bytes(), idna::AsciiDenyList::EMPTY).ok()?;
    (!out.is_empty()).then(|| out.into_owned())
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
            .saturating_mul(u64::from(radix))
            .saturating_add(u64::from(c.to_digit(radix)?));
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
    // nums.len() is 1..=4 here and i < 3 below, so the u32 conversions never fail.
    let len = u32::try_from(nums.len()).ok()?;
    if init.iter().any(|n| *n > 255) || *last >= 256u64.pow(5 - len) {
        return None;
    }
    let mut v = *last;
    for (i, n) in init.iter().enumerate() {
        v += n * 256u64.pow(3 - u32::try_from(i).ok()?);
    }
    Some(format!(
        "{}.{}.{}.{}",
        v >> 24,
        (v >> 16) & 255,
        (v >> 8) & 255,
        v & 255
    ))
}

#[expect(
    clippy::many_single_char_names,
    reason = "names follow the WHATWG IPv6 parser spec"
)]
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
                // WHATWG: piece * 0x100 + ipv4Piece; first byte <= 255, so it fits in u16.
                addr[piece] = u16::try_from(u32::from(addr[piece]) * 0x100 + v4?).ok()?;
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
        // At most 4 hex digits, so value <= 0xFFFF.
        addr[piece] = u16::try_from(value).ok()?;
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
        let _ = write!(o, "{v:x}");
        if i != 7 {
            o.push(':');
        }
    }
    o
}
