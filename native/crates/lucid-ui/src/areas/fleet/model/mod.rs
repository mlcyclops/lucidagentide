// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fleet area's pure model: board rules, dock rules, lane groups and the lane view rules, ported from the TS
//! renderer. No egui, no IO. Golden cases from `native/fixtures/lucid-ui/fleet/gen.ts` pin the string rules.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "wired by the next PR of the fleet chain")
)]

pub(crate) mod boards;
pub(crate) mod dock;
pub(crate) mod groups;
pub(crate) mod lane_view_model;

/// JS `\s`: Unicode whitespace (minus U+0085, which JS does not count) plus the BOM.
fn js_ws(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// JS `String.prototype.trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(js_ws)
}

/// JS `s.replace(/\s+/g, " ")`.
fn fold_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for c in s.chars() {
        if js_ws(c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}

/// Length in UTF-16 units (JS `.length`).
fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// JS `s.slice(0, n)` by UTF-16 units. A surrogate pair cut in half by JS is dropped whole here (Rust strings hold
/// no lone surrogate).
fn clip_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

#[cfg(test)]
pub(crate) mod golden {
    //! Reader for `golden.tsv`: one case per line, tab-separated `fn`, `expected`, `args...`, with `\\`, `\t`, `\n`,
    //! `\r` escaped.

    /// One golden case.
    #[derive(Debug)]
    pub(crate) struct Case {
        /// TS function name.
        pub(crate) f: String,
        /// Expected output as the TS produced it.
        pub(crate) expected: String,
        /// Arguments.
        pub(crate) args: Vec<String>,
    }

    fn unescape(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.next() {
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some(o) => out.push(o),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Every golden case.
    pub(crate) fn cases() -> Vec<Case> {
        include_str!("../../../../../../fixtures/lucid-ui/fleet/golden.tsv")
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let mut cols = l.split('\t').map(unescape);
                Case {
                    f: cols.next().unwrap_or_default(),
                    expected: cols.next().unwrap_or_default(),
                    args: cols.collect(),
                }
            })
            .collect()
    }

    #[test]
    fn helpers() {
        assert_eq!(super::fold_ws(" a \t\n b "), " a b ");
        assert_eq!(super::js_trim("\u{feff} x \u{a0}"), "x");
        assert_eq!(super::clip_utf16("a\u{1f600}b", 2), "a");
        assert_eq!(super::utf16_len("a\u{1f600}"), 3);
    }
}
