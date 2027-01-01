// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `redactSecrets` of `desktop/ask_lucid_screen.ts`: anything shaped like a key, token or password value goes.

use std::borrow::Cow;
use std::sync::LazyLock;

use lucid_session::util::{is_js_ws, len_utf16};
use regex::{Captures, Regex};

/// What is written where a secret was removed.
pub const REDACTED: &str = "[redacted]";

/// `(?-u:\b)` and `(?i-u:..)` keep the ASCII word boundary and ASCII case folding of a JavaScript
/// regex without the `u` flag, and `[\s\x{FEFF}--\x{85}]` is JavaScript's `\s`.
struct Patterns {
    shapes: Vec<Regex>,
    /// Values the text around them names: the first group stays, what follows goes.
    places: Vec<Regex>,
    label: Regex,
    long_run: Regex,
}

impl Patterns {
    fn compile() -> Result<Self, regex::Error> {
        let shapes = [
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
            r"(?-u:\b)eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
            r"(?-u:\b)(?:sk|pk|rk)-[A-Za-z0-9_-]{16,}",
            r"(?-u:\b)(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}",
            r"(?-u:\b)github_pat_[A-Za-z0-9_]{20,}",
            r"(?-u:\b)xox[abeprs]-[A-Za-z0-9-]{10,}",
            r"(?-u:\b)AKIA[0-9A-Z]{16}(?-u:\b)",
            r"(?-u:\b)AIza[0-9A-Za-z_-]{30,}",
            r"(?-u:\b)(?i-u:Bearer)[\s\x{FEFF}--\x{85}]+[A-Za-z0-9._~+/=-]{16,}",
            r"(?-u:\b)glpat-[A-Za-z0-9_-]{20,}",
        ];
        // The password of `scheme://user:pass@host`, a Basic authorization header, a secret in a link's query.
        // The first keeps its `@`, which is the second group.
        let places = [
            r"((?-u:\b)[A-Za-z][A-Za-z0-9+.-]*://[^\s\x{FEFF}/:@--\x{85}]*:)[^\s\x{FEFF}/--\x{85}]+(@)",
            r#"((?-u:\b)(?i-u:authorization)["']?[\s\x{FEFF}--\x{85}]*[:=][\s\x{FEFF}--\x{85}]*["']?(?i-u:basic)[\s\x{FEFF}--\x{85}]+)[A-Za-z0-9+/=]{8,}"#,
            r#"([?&](?:[A-Za-z0-9_-]*[_-])?(?i-u:token|secret|password|passwd|apikey|api_key|auth|signature|sig|key)=)[^&#\s\x{FEFF}"'--\x{85}]{6,}"#,
        ];
        Ok(Self {
            shapes: shapes
                .into_iter()
                .map(Regex::new)
                .collect::<Result<_, _>>()?,
            places: places
                .into_iter()
                .map(Regex::new)
                .collect::<Result<_, _>>()?,
            label: Regex::new(
                r#"(?:(?-u:\b)|_)(?i-u:pass(?:word|wd|phrase)?|secret|token|api[ _-]?key|access[ _-]?key|auth(?:orization)?)["']?[\s\x{FEFF}--\x{85}]*[:=][\s\x{FEFF}--\x{85}]*"#,
            )?,
            long_run: Regex::new(r"[A-Za-z0-9+_=-]{32,}")?,
        })
    }
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| Patterns::compile().ok());

/// The byte length of the secret value at the start of `rest`:
/// `(?!\[redacted\])("[^"\n]{4,}"|'[^'\n]{4,}'|[^\s,;]{6,})` (the `regex` crate has no lookahead).
fn secret_value_len(rest: &str) -> Option<usize> {
    if rest
        .get(..REDACTED.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(REDACTED))
    {
        return None;
    }
    if let Some(quote @ ('"' | '\'')) = rest.chars().next()
        && let Some(end) = rest[1..].find([quote, '\n'])
        && rest[1 + end..].starts_with(quote)
        && len_utf16(&rest[1..=end]) >= 4
    {
        return Some(end + 2);
    }
    let end = rest
        .find(|c| is_js_ws(c) || c == ',' || c == ';')
        .unwrap_or(rest.len());
    (len_utf16(&rest[..end]) >= 6).then_some(end)
}

/// `password: hunter2`, `DB_PASSWORD=abc123`, `"token":"abc123"`: the label stays, the value goes.
fn redact_labelled(text: &str, label: &Regex) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(found) = label.find_at(text, from) {
        if let Some(len) = secret_value_len(&text[found.end()..]) {
            out.push_str(&text[copied..found.end()]);
            out.push_str(REDACTED);
            copied = found.end() + len;
            from = copied;
        } else {
            // A label starts with an ASCII letter or `_`, so one byte on is a char boundary.
            from = found.start() + 1;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// `text` with anything shaped like a key, token or password value replaced by `[redacted]`.
/// If the patterns cannot be built, the whole text is withheld.
#[must_use]
pub fn redact_secrets(text: &str) -> String {
    let Some(patterns) = PATTERNS.as_ref() else {
        return REDACTED.to_owned();
    };
    let mut out = Cow::Borrowed(text);
    for shape in &patterns.shapes {
        if shape.is_match(&out) {
            out = Cow::Owned(shape.replace_all(&out, REDACTED).into_owned());
        }
    }
    for place in &patterns.places {
        if place.is_match(&out) {
            let kept = |found: &Captures<'_>| {
                let after = found.get(2).map_or("", |m| m.as_str());
                format!("{}{REDACTED}{after}", &found[1])
            };
            out = Cow::Owned(place.replace_all(&out, kept).into_owned());
        }
    }
    let out = redact_labelled(&out, &patterns.label);
    patterns
        .long_run
        .replace_all(&out, |found: &Captures<'_>| {
            let run = &found[0];
            let hash = run.len() >= 40 && run.bytes().all(|b| b.is_ascii_hexdigit());
            let random = run.bytes().any(|b| b.is_ascii_uppercase())
                && run.bytes().any(|b| b.is_ascii_lowercase())
                && run.bytes().any(|b| b.is_ascii_digit());
            if hash || random { REDACTED } else { run }.to_owned()
        })
        .into_owned()
}
