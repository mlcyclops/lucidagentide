// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The text format of the premium tooltip (`desktop/renderer/tip_text.ts`, P-TIP.1, ADR-0599).
//!
//! A tip value is `Title|Description` (title optional). The first unescaped `|` separates; a
//! literal pipe inside either part is written `\|`.

/// Escape the `|` separator so `s` reads as literal text inside a tip value.
pub fn tip_esc(s: &str) -> String {
    s.replace('|', "\\|")
}

/// The tip value for a title and optional description. With no (or an empty) description the
/// value is a one-line tip. Empty in, empty out.
pub fn tip_value(title: &str, desc: Option<&str>) -> String {
    match desc {
        None | Some("") => tip_esc(title),
        Some(d) => format!("{}|{}", tip_esc(title), tip_esc(d)),
    }
}

/// A parsed tip: the bold title (may be empty) and the body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tip {
    /// Bold title line; empty for a one-line tip.
    pub title: String,
    /// Body text.
    pub desc: String,
}

/// Split a tip value into title and body. Only the first unescaped `|` separates; every `\|`
/// reads back as a literal pipe.
pub fn parse_tip(raw: &str) -> Tip {
    let b = raw.as_bytes();
    let cut = (0..b.len()).find(|&i| b[i] == b'|' && (i == 0 || b[i - 1] != b'\\'));
    let unesc = |s: &str| s.replace("\\|", "|");
    match cut {
        None => Tip {
            title: String::new(),
            desc: unesc(raw),
        },
        Some(i) => Tip {
            title: unesc(&raw[..i]),
            desc: unesc(&raw[i + 1..]),
        },
    }
}

/// The accessible name an icon-only control takes from its tip (#773): the title, else the body,
/// trimmed. Empty in, empty out.
pub fn tip_name(raw: &str) -> String {
    let Tip { title, desc } = parse_tip(raw);
    let t = title.trim();
    if t.is_empty() { desc.trim() } else { t }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tip(title: &str, desc: &str) -> Tip {
        Tip {
            title: title.into(),
            desc: desc.into(),
        }
    }

    #[test]
    fn a_bare_value_is_a_body_with_no_title() {
        assert_eq!(parse_tip("Edit this file"), tip("", "Edit this file"));
    }

    #[test]
    fn the_first_pipe_separates_title_from_body() {
        assert_eq!(
            parse_tip("Ask Lucid|A side conversation"),
            tip("Ask Lucid", "A side conversation")
        );
    }

    #[test]
    fn a_later_pipe_stays_in_the_body() {
        assert_eq!(parse_tip("T|a|b"), tip("T", "a|b"));
    }

    #[test]
    fn an_escaped_pipe_is_literal_text() {
        assert_eq!(tip_esc("a|b"), "a\\|b");
        assert_eq!(parse_tip(&tip_esc("a|b")), tip("", "a|b"));
    }

    #[test]
    fn tip_value_round_trips_titles_and_bodies_with_pipes() {
        assert_eq!(parse_tip(&tip_value("x|y", Some("p|q"))), tip("x|y", "p|q"));
        assert_eq!(parse_tip(&tip_value("only|one", None)), tip("", "only|one"));
        assert_eq!(tip_value("Label", Some("")), "Label");
        assert_eq!(tip_value("", None), "");
    }

    #[test]
    fn backslashes_that_do_not_guard_a_pipe_are_untouched() {
        assert_eq!(
            parse_tip(&tip_value("C:\\Users\\me\\repo", None)),
            tip("", "C:\\Users\\me\\repo")
        );
    }

    #[test]
    fn tip_name_uses_the_title_when_there_is_one() {
        assert_eq!(tip_name("Security|Scan findings"), "Security");
    }

    #[test]
    fn tip_name_falls_back_to_the_body() {
        assert_eq!(tip_name("  Send  "), "Send");
    }

    #[test]
    fn tip_name_reads_escaped_pipes_as_literal() {
        assert_eq!(tip_name("A \\| B|desc"), "A | B");
    }

    #[test]
    fn tip_name_empty_in_empty_out() {
        assert_eq!(tip_name(""), "");
        assert_eq!(tip_name("   |  "), "");
    }
}
