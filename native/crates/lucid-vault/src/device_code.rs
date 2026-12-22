// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `OpenAI` device-code sign-in, read safely from the auth broker's output (port of `device_code.ts`).

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

/// A broker id whose credential lands under another provider id, plus the hosts the UI may open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceAlias {
    /// Provider id the vault files the credential under.
    pub stores_as: &'static str,
    /// Exact hosts the UI may open for this login.
    pub hosts: &'static [&'static str],
}

static ALIASES: [(&str, DeviceAlias); 1] = [(
    "openai-codex-device",
    DeviceAlias {
        stores_as: "openai-codex",
        hosts: &["auth.openai.com"],
    },
)];

/// The alias entry for a broker id, if it is a device login.
pub fn device_login_alias(id: &str) -> Option<&'static DeviceAlias> {
    ALIASES.iter().find(|(k, _)| *k == id).map(|(_, a)| a)
}

/// The provider id the vault files `oauth_id`'s credential under (the id itself for non-aliases).
pub fn vault_provider_for(oauth_id: &str) -> String {
    device_login_alias(oauth_id)
        .map_or(oauth_id, |a| a.stores_as)
        .to_owned()
}

/// Whether the broker flow shows a code the user types on the provider's page.
pub fn is_show_code_login(oauth_id: &str) -> bool {
    device_login_alias(oauth_id).is_some()
}

/// Whether `url` is one the alias may open: https only, exact host match on the allowlist.
///
/// Small WHATWG-style parse: trims C0/space, drops tab/CR/LF, case-folds scheme and host, ignores userinfo
/// and a valid port, percent-decodes the host. No IDNA (see PORTING.md).
pub fn device_url_allowed(oauth_id: &str, url: &str) -> bool {
    let Some(alias) = device_login_alias(oauth_id) else {
        return false;
    };
    let cleaned: String = url
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let Some((scheme, rest)) = cleaned.split_once(':') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let auth = &rest[..end];
    let hostport = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    let host = match hostport.rsplit_once(':') {
        Some((h, p)) => {
            if !p.bytes().all(|b| b.is_ascii_digit())
                || (!p.is_empty() && p.parse::<u16>().is_err())
            {
                return false;
            }
            h
        }
        None => hostport,
    };
    let Some(host) = percent_decode_host(host) else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    alias.hosts.contains(&host.as_str())
}

/// WHATWG host percent-decoding; `None` when the bytes are not UTF-8.
fn percent_decode_host(h: &str) -> Option<String> {
    let b = h.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| char::from(x).to_digit(16);
        if b[i] == b'%'
            && let (Some(hi), Some(lo)) = (
                b.get(i + 1).and_then(|x| hex(*x)),
                b.get(i + 2).and_then(|x| hex(*x)),
            )
        {
            out.push(u8::try_from(hi * 16 + lo).expect("two hex digits fit in u8"));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

// JS `[^\S\r\n]`: horizontal whitespace of JS's `\s` set.
const HS: &str = r"[\t\x0B\x0C \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF]";

static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]")
        .expect("ansi regex")
});
static INSTRUCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i-u:\b(?:Enter code|Enter this one-time code)\b){HS}*:?"
    ))
    .expect("instruction regex")
});
const CODE: &str = r"((?i-u:[A-Z0-9]{4,8}-[A-Z0-9]{4,8}))";
static CODE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^{HS}*(?:\r?\n{HS}*)?{CODE}{HS}*\r?\n")).expect("code line regex")
});
static CODE_FINAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^{HS}*(?:\r?\n{HS}*)?{CODE}{HS}*(?:\r?\n|$)")).expect("code final regex")
});

/// Removes ANSI CSI/OSC and two-byte escape sequences.
pub fn strip_ansi(text: &str) -> Cow<'_, str> {
    ANSI.replace_all(text, "")
}

/// The device code in `text`, only when a standalone code-shaped token follows the official instruction.
///
/// `None` also means the code has not fully arrived (no line break after it) unless `final_` is true.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS signature (text, final) the differential replays"
)]
pub fn extract_device_code(text: &str, final_: bool) -> Option<String> {
    let visible = strip_ansi(text);
    let at = INSTRUCTION.find(&visible)?;
    let re = if final_ { &*CODE_FINAL } else { &*CODE_LINE };
    re.captures(&visible[at.end()..])
        .map(|c| c[1].to_ascii_uppercase())
}

/// Bounded, chunk-safe reader over a broker's stdout. `Debug` never prints the transcript or the code.
#[derive(Clone)]
pub struct DeviceCodeScanner {
    tail: String,
    code: Option<String>,
    keep: usize,
}

impl std::fmt::Debug for DeviceCodeScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceCodeScanner")
            .field("tail_len", &self.tail.len())
            .field("has_code", &self.code.is_some())
            .field("keep", &self.keep)
            .finish()
    }
}

impl DeviceCodeScanner {
    /// Keeps the last `keep` characters across chunks (`0` keeps everything, as JS `slice(-0)` does).
    pub fn new(keep: usize) -> Self {
        Self {
            tail: String::new(),
            code: None,
            keep,
        }
    }

    /// Feeds a chunk; returns the code once a complete instruction and code have been seen.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors the TS method push(chunk, final)"
    )]
    pub fn push(&mut self, chunk: &str, final_: bool) -> Option<String> {
        if self.code.is_some() {
            return self.code.clone();
        }
        self.tail.push_str(chunk);
        if self.keep > 0 {
            let n = self.tail.chars().count();
            if n > self.keep {
                let cut = self
                    .tail
                    .char_indices()
                    .nth(n - self.keep)
                    .map_or(self.tail.len(), |(i, _)| i);
                self.tail.drain(..cut);
            }
        }
        self.code = extract_device_code(&self.tail, final_);
        self.code.clone()
    }

    /// The code, once found.
    pub fn code(&self) -> Option<String> {
        self.code.clone()
    }
}

impl Default for DeviceCodeScanner {
    fn default() -> Self {
        Self::new(2048)
    }
}
