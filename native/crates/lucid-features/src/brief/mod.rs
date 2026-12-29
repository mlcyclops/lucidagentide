// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The texts of the engineering brief, a port of `harness/brief/`: the update read from a repo's own logs, the written
//! brief and podcast script per audience, the control crosswalk with its exports, and the change annexes.
//!
//! Everything here is pure: log texts, git output, labels and dates come in as arguments. The records of an update are
//! those of `lucid_workspace::repo_activity`, which folds the measured activity into them.

pub mod change_graph;
pub mod compliance;
pub mod engineering_update;

use std::borrow::Cow;
use std::sync::LazyLock;

use lucid_session::util::js_trim;
use regex::Regex;

/// JavaScript `\s` as a class: Rust's `\s` has U+0085 and lacks U+FEFF.
const WS: &str = r"[[\s\x{feff}]--\x{85}]";

fn pattern(p: &str) -> Regex {
    Regex::new(p).expect("static pattern compiles")
}

/// `text.replace(re, to)`, without a copy when nothing matches.
fn replace(text: String, re: &Regex, to: &str) -> String {
    match re.replace_all(&text, to) {
        Cow::Borrowed(_) => text,
        Cow::Owned(new) => new,
    }
}

/// `title` without a leading increment or ADR code and the separator after it.
fn without_lead_code(title: &str) -> Cow<'_, str> {
    static LEAD: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^{WS}*(?i-u:ADR-[0-9]+|[A-Z][A-Z0-9]*-[A-Z0-9.]+|P-[A-Z]+(?:\.[A-Za-z0-9]+)*){WS}*[-\x{{2013}}\x{{b7}}:]{WS}*"
        ))
    });
    LEAD.replace(title, "")
}

/// `s` without ADR ids, increment codes, issue numbers and version tags, and without the punctuation they leave.
fn scrub_codes(s: &str) -> String {
    static RULES: LazyLock<[(Regex, &str); 9]> = LazyLock::new(|| {
        [
            (pattern(r"(?-u:\b)(?i-u:ADR)-[0-9]+(?-u:\b)"), ""),
            (pattern(r"(?-u:\b)P-[A-Z]+(?:\.[A-Za-z0-9]+)*(?-u:\b)"), ""),
            (pattern(r"(?-u:\b)[A-Z]{2,}-[0-9]+(?-u:\b)"), ""),
            (pattern(r"#[0-9]+(?-u:\b)"), ""),
            (pattern(r"(?-u:\b)v?[0-9]+\.[0-9]+\.[0-9]+(?-u:\b)"), ""),
            (pattern(&format!(r"\({WS}*[,\x{{b7}};/-]*{WS}*\)")), ""),
            (pattern(&format!(r"^(?:{WS}|[,\x{{b7}};:/-])+")), ""),
            (pattern(&format!(r"{WS}+([,.;:\x{{b7}}])")), "$1"),
            (pattern(&format!("{WS}{{2,}}")), " "),
        ]
    });
    let text = RULES
        .iter()
        .fold(s.to_owned(), |text, (re, to)| replace(text, re, to));
    js_trim(&text).to_owned()
}

/// `s.charAt(0).toUpperCase() + s.slice(1)`: a first character outside the Basic Multilingual Plane stays.
fn capitalized(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) if first.len_utf16() == 1 => {
            first.to_uppercase().chain(chars).collect::<String>()
        }
        _ => s.to_owned(),
    }
}
