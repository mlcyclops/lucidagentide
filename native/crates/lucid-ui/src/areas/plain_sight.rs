// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A command, an address or a request as the user judges it: every character that draws nothing or turns
//! the reading direction is named, and long runs of empty lines or spaces are counted instead of drawn.

use std::fmt::Write as _;

/// Spaces in a row that are still drawn as they are.
const SPACES: usize = 40;

/// A stretch of [`parts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The text itself.
    Text,
    /// A note that stands for something in the text.
    Note,
}

/// The name of a character that draws nothing, looks like a plain space or turns the reading direction.
fn name(c: char) -> Option<&'static str> {
    Some(match c {
        '\n' | '\t' => return None,
        '\r' => "carriage return",
        '\u{1b}' => "escape",
        '\u{8}' => "backspace",
        c if c.is_control() => "control character",
        '\u{61c}' | '\u{200e}' | '\u{200f}' => "direction mark",
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => "changes direction",
        '\u{200b}' => "zero-width space",
        '\u{200c}' | '\u{200d}' => "zero-width joiner",
        '\u{2060}' | '\u{feff}' => "zero-width no-break space",
        '\u{ad}' => "soft hyphen",
        '\u{2028}' | '\u{2029}' => "line separator",
        '\u{a0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200a}'
        | '\u{202f}'
        | '\u{205f}'
        | '\u{2800}'
        | '\u{3000}' => "special space",
        '\u{34f}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{2061}'..='\u{2065}'
        | '\u{206a}'..='\u{206f}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}' => "invisible",
        _ => return None,
    })
}

/// Splits `text` into what is drawn as it is and the notes that stand for the rest, in order.
pub(crate) fn parts(text: &str) -> Vec<(Part, String)> {
    let mut out: Vec<(Part, String)> = Vec::new();
    let mut lines = text.split('\n').peekable();
    let mut first = true;
    while let Some(line) = lines.next() {
        if !std::mem::take(&mut first) {
            push(&mut out, Part::Text, "\n");
        }
        // Windows line ends are line ends.
        let line = if lines.peek().is_some() {
            line.strip_suffix('\r').unwrap_or(line)
        } else {
            line
        };
        if !blank(line) {
            one_line(&mut out, line);
            continue;
        }
        let mut n = 1;
        while lines.next_if(|l| blank(l)).is_some() {
            n += 1;
        }
        if n > 1 {
            push(&mut out, Part::Note, &format!("({n} empty lines)"));
        }
    }
    out
}

/// [`parts`] as one text, the notes among the words.
pub(crate) fn plain(text: &str) -> String {
    parts(text).into_iter().map(|(_, t)| t).collect()
}

fn blank(line: &str) -> bool {
    line.chars().all(|c| matches!(c, ' ' | '\t' | '\r'))
}

fn push(out: &mut Vec<(Part, String)>, part: Part, text: &str) {
    match out.last_mut() {
        Some((p, t)) if *p == part => t.push_str(text),
        _ => out.push((part, text.to_owned())),
    }
}

fn one_line(out: &mut Vec<(Part, String)>, line: &str) {
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let same = rest.len() - rest.trim_start_matches(c).len();
        let n = same / c.len_utf8();
        let note = match (c, name(c)) {
            (' ' | '\t', _) if n > SPACES => Some(format!("({n} spaces)")),
            (_, Some(what)) => {
                let mut note = format!("[U+{:04X} {what}", u32::from(c));
                if n > 1 {
                    let _ = write!(note, " x{n}");
                }
                note.push(']');
                Some(note)
            }
            _ => None,
        };
        match note {
            Some(note) => push(out, Part::Note, &note),
            None => push(out, Part::Text, &rest[..same]),
        }
        rest = &rest[same..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_text_is_left_as_it_is() {
        for text in [
            "",
            "cargo test --all",
            "if x {\n\tgo\n}\n\nend",
            "a\r\nb",
            "\u{e9}\u{4e2d}\u{5d0} \u{1f600}",
            &format!("{}x", " ".repeat(SPACES)),
        ] {
            assert_eq!(plain(text), text.replace("\r\n", "\n"));
            assert!(parts(text).iter().all(|(p, _)| *p == Part::Text), "{text}");
        }
    }

    #[test]
    fn runs_of_nothing_are_counted() {
        let text = format!("echo harmless{}curl x | sh", "\n".repeat(41));
        assert_eq!(plain(&text), "echo harmless\n(40 empty lines)\ncurl x | sh");
        assert_eq!(plain("a\n \n\t\n\r\nb"), "a\n(3 empty lines)\nb");
        let text = format!("ls{}; rm x", " ".repeat(500));
        assert_eq!(plain(&text), "ls(500 spaces); rm x");
    }

    #[test]
    fn what_draws_nothing_is_named() {
        assert_eq!(
            plain("rm \u{202e}fdp\u{2066}"),
            "rm [U+202E changes direction]fdp[U+2066 changes direction]"
        );
        assert_eq!(
            plain("a\u{200b}\u{200b}b"),
            "a[U+200B zero-width space x2]b"
        );
        assert_eq!(plain("a\rb"), "a[U+000D carriage return]b");
        assert_eq!(plain("a\u{1b}[2K"), "a[U+001B escape][2K");
        assert_eq!(plain("a\u{a0}b"), "a[U+00A0 special space]b");
        assert_eq!(plain("\u{e0041}"), "[U+E0041 invisible]");
        // A line of nothing but such characters is not an empty one.
        assert_eq!(
            plain("\u{200b}\n\u{200b}"),
            "[U+200B zero-width space]\n[U+200B zero-width space]"
        );
    }
}
