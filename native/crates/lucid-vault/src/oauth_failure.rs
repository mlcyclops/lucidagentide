// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Remember why an OAuth login died after the browser said "success" (port of `oauth_failure.ts`).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::js_trim;

/// The last recorded failure for a login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OauthFailure {
    /// Failure text.
    pub message: String,
    /// Caller clock (ms since epoch) when it was recorded.
    pub at: i64,
}

const PROJECT_REQUIRED_HINT: &str = "Google asked for a Cloud project, which only Workspace and Enterprise accounts need. A personal Google AI Pro / Ultra account signs in with the \u{201c}Google \u{b7} Antigravity (AI Pro / Ultra)\u{201d} card and needs no Cloud project. A Workspace or Enterprise account uses the \u{201c}Google Cloud \u{b7} Gemini Enterprise\u{201d} card.";

static PROJECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u:GOOGLE_CLOUD_PROJECT|Cloud project)").expect("project regex")
});
static ANSI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").expect("ansi regex"));
static ERRORISH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u:error|fail(?:ed|ure)?|requires|denied|forbidden|invalid|expired|cancell?ed|timed? ?out|exception|unauthorized|not authorized|quota)")
        .expect("errorish regex")
});
static ERROR_PROP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:[A-Za-z_$][A-Za-z0-9_$]*: (?:"[^"]*"|undefined|null|true|false|-?[0-9]+),?|at [^\t\n\x0B\x0C\r \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF][^\n\r\u2028\u2029]*)$"#,
    )
    .expect("error prop regex")
});

/// A short next-step sentence for a recorded failure, or `""` when there is nothing to add.
pub fn oauth_failure_hint(message: &str) -> String {
    if PROJECT_RE.is_match(message) {
        PROJECT_REQUIRED_HINT.to_owned()
    } else {
        String::new()
    }
}

fn clean_lines(s: &str) -> Vec<String> {
    let plain = ANSI_RE.replace_all(s, "");
    plain
        .split('\n')
        .map(|l| js_trim(l).to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

fn pick(ls: &[String]) -> String {
    for i in (0..ls.len()).rev() {
        if ERRORISH_RE.is_match(&ls[i]) {
            let mut block = vec![ls[i].as_str()];
            for next in ls.iter().skip(i + 1).take(2) {
                if ERROR_PROP_RE.is_match(next) {
                    break;
                }
                block.push(next);
            }
            return block.join(" ");
        }
    }
    String::new()
}

/// Picks the most meaningful failure text from a broker's drained stdout and stderr.
///
/// `cap` counts chars (TS counted UTF-16 units). `cap == 0` drops the last char then appends the ellipsis,
/// as JS `slice(0, -1)` does.
pub fn extract_oauth_failure(out: &str, err: &str, cap: usize) -> String {
    let err_lines = clean_lines(err);
    let out_lines = clean_lines(out);
    let mut msg = pick(&err_lines);
    if msg.is_empty() {
        msg = pick(&out_lines);
    }
    if msg.is_empty() {
        msg = err_lines
            .last()
            .or(out_lines.last())
            .cloned()
            .unwrap_or_default();
    }
    let n = msg.chars().count();
    if n > cap {
        let keep = if cap == 0 { n - 1 } else { cap - 1 };
        let mut s: String = msg.chars().take(keep).collect();
        s.push('\u{2026}');
        return s;
    }
    msg
}

/// Caller-owned store of the last failure per login id (the TS module-level map).
#[derive(Debug, Default)]
pub struct OauthFailures {
    map: HashMap<String, OauthFailure>,
}

impl OauthFailures {
    /// Records a failure (an empty message records a generic one) and returns it.
    pub fn record(&mut self, oauth_id: &str, message: &str, now_ms: i64) -> OauthFailure {
        let message = if message.is_empty() {
            "Sign-in did not complete (the login helper exited without saving a credential)."
                .to_owned()
        } else {
            message.to_owned()
        };
        let f = OauthFailure {
            message,
            at: now_ms,
        };
        self.map.insert(oauth_id.to_owned(), f.clone());
        f
    }

    /// Forgets the failure for `oauth_id`.
    pub fn clear(&mut self, oauth_id: &str) {
        self.map.remove(oauth_id);
    }

    /// The recorded failure for `oauth_id`.
    pub fn get(&self, oauth_id: &str) -> Option<&OauthFailure> {
        self.map.get(oauth_id)
    }
}
