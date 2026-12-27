// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A streamed text cut in the middle of an emoji. JavaScript joins the two halves by appending one
//! string to the other; a Rust string cannot hold half of a surrogate pair, so `lucid_base::json`
//! reads U+FFFD and the halves are found in the line itself.

/// The halves at the ends of the strings of one message, as UTF-16 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Halves {
    /// The second half of a pair, at the start of a string.
    pub first: Option<u16>,
    /// The first half of a pair, at the end of a string.
    pub last: Option<u16>,
}

impl Halves {
    /// None when no string of the JSON text `line` begins or ends in a half.
    pub(super) fn of(line: &str) -> Option<Self> {
        const ESCAPE: usize = r"\ud83e".len();
        let bytes = line.as_bytes();
        let unit = |at: usize| {
            let hex = bytes.get(at..at + ESCAPE)?.strip_prefix(br"\u")?;
            let hex = std::str::from_utf8(hex).ok()?;
            u16::from_str_radix(hex, 16).ok()
        };
        let (mut first, mut last) = (None, None);
        // Almost no line has an escaped surrogate at all.
        for (at, _) in line.match_indices(r"\u") {
            match unit(at) {
                Some(half @ 0xDC00..=0xDFFF) if at > 0 && bytes[at - 1] == b'"' => {
                    first = first.or(Some(half));
                }
                Some(half @ 0xD800..=0xDBFF) if bytes.get(at + ESCAPE) == Some(&b'"') => {
                    last = Some(half);
                }
                _ => {}
            }
        }
        (first.is_some() || last.is_some()).then_some(Self { first, last })
    }

    /// The emoji that `last` of one piece and `first` of the next make.
    pub fn join(last: u16, first: u16) -> Option<char> {
        char::decode_utf16([last, first]).next()?.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_halves_at_the_ends_of_a_string_count() {
        let of = |line| Halves::of(line).map(|h| (h.first, h.last));
        assert_eq!(of(r#"{"text":"crab \ud83e"}"#), Some((None, Some(0xD83E))));
        assert_eq!(of(r#"{"text":"\uDD80 crab"}"#), Some((Some(0xDD80), None)));
        assert_eq!(
            of(r#"{"text":"\udd80\ud83e"}"#),
            Some((Some(0xDD80), Some(0xD83E)))
        );
        for whole in [
            r#"{"text":"\ud83e\udd80"}"#,
            r#"{"text":"a \ud83e b"}"#,
            r#"{"text":"\u00e9"}"#,
            r#"{"text":"\u12"}"#,
            r#"{"text":"plain"}"#,
        ] {
            assert_eq!(of(whole), None, "{whole}");
        }
        assert_eq!(Halves::join(0xD83E, 0xDD80), Some('🦀'));
        assert_eq!(Halves::join(0xDD80, 0xD83E), None);
    }
}
