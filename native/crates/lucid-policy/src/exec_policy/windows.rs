// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which command lines sh, cmd and `PowerShell` read the same way. On Windows a line may go to any of the three, so only
//! a line made of the plain forms below is known there; every other line is one nobody has read.
//!
//! A line is plain when it is a program and its words, with blanks and tabs between them, and
//! - the program is a bare name, or a path from the root or from a drive;
//! - a word is made of letters, digits and `_ - . / : = , + ~ @ % * ? [ ]`, each where all three take it as text, and a `\`
//!   between two parts of a path;
//! - a word may end in `"..."`, or be one. The text in it holds nothing that one of the three replaces or ends it at;
//! - a name may end in one `^` (`HEAD^`).
//!
//! `shells.rs` runs lines through the real shells and compares the words.

use std::borrow::Cow;

#[cfg(test)]
mod shells;

/// Words that start no program themselves and may start the one after them, in one of the three.
const KEYWORDS: [&str; 30] = [
    "begin", "break", "case", "continue", "coproc", "data", "do", "done", "elif", "else", "end",
    "esac", "exit", "fi", "filter", "for", "function", "if", "in", "process", "return", "select",
    "switch", "then", "throw", "trap", "try", "until", "using", "while",
];

/// What the shells make of `line`, one text for each way to read it, or `None` when it is not plain. The texts differ in
/// a `\` between parts of a path, which sh takes out, and in a `^`, which cmd can take out.
pub(super) fn readings(line: &str) -> Option<Vec<Cow<'_, str>>> {
    // The `\` outside quotes, in order.
    let mut backslashes = Vec::new();
    let (mut at, mut words, mut quotes) = (0, 0, 0);
    let mut quoted_program = false;
    loop {
        at += line[at..].len() - line[at..].trim_start_matches([' ', '\t']).len();
        let rest = &line[at..];
        if rest.is_empty() {
            break;
        }
        let end = rest.find([' ', '\t', '"']).unwrap_or(rest.len());
        let (bare, mut len) = (&rest[..end], end);
        let mut body = None;
        if let Some(quoted) = rest[end..].strip_prefix('"') {
            let close = quoted.find('"')?;
            if !quoted[close + 1..].is_empty() && !quoted[close + 1..].starts_with([' ', '\t']) {
                return None;
            }
            body = Some(&quoted[..close]);
            len = end + close + 2;
            quotes += 1;
        }
        let plain = match (words, body) {
            (0, None) => is_program(bare),
            (0, Some(body)) => {
                quoted_program = true;
                bare.is_empty() && is_program(body)
            }
            (_, None) => is_bare_word(bare),
            (_, Some(body)) => is_prefix(bare) && is_quoted_text(bare, body),
        };
        // `PowerShell` stops reading at a word that is `--%`.
        if !plain || rest[..len].replace('"', "").starts_with("--%") {
            return None;
        }
        backslashes.extend(bare.match_indices('\\').map(|(i, _)| at + i));
        words += 1;
        at += len;
    }
    // `cmd /c` can take the first and the last quote of a line out when it starts with one.
    if words == 0 || (quoted_program && quotes > 1) || holds_cmd_variable(line) {
        return None;
    }
    let caret = line.contains('^');
    if backslashes.is_empty() && !caret {
        return Some(vec![Cow::Borrowed(line)]);
    }
    let with = |put: &str| {
        let mut text = String::with_capacity(line.len());
        let mut from = 0;
        for i in &backslashes {
            text.push_str(&line[from..*i]);
            text.push_str(put);
            from = i + 1;
        }
        text.push_str(&line[from..]);
        text
    };
    let windows = with("/");
    let mut all = Vec::with_capacity(3);
    if caret {
        all.push(Cow::Owned(windows.replace('^', "")));
    }
    all.push(Cow::Owned(windows));
    if !backslashes.is_empty() {
        all.push(Cow::Owned(with("")));
    }
    Some(all)
}

/// A bare name, or a path from the root or a drive. cmd ends a name at a `/`, so the two separators do not mix.
fn is_program(word: &str) -> bool {
    re!(
        "^(?:[A-Za-z]:(?:/[A-Za-z0-9_][A-Za-z0-9_.+-]*)+|[A-Za-z]:(?:\\\\[A-Za-z0-9_][A-Za-z0-9_.+-]*)+|(?:/[A-Za-z0-9_][A-Za-z0-9_.+-]*)+|[A-Za-z0-9_][A-Za-z0-9_.+-]*)$"
    )
    .is_match(word)
        && !KEYWORDS.iter().any(|k| word.eq_ignore_ascii_case(k))
}

/// An option with one dash. `PowerShell` splits it at a dot, can split it at a colon, and reads a list at a comma.
fn is_short_option(word: &str) -> bool {
    word.starts_with('-') && word[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

/// A word without quotes.
fn is_bare_word(word: &str) -> bool {
    // `HEAD^`: cmd takes the `^` out, the others keep it.
    if let Some(name) = word.strip_suffix('^') {
        return re!("^[A-Za-z0-9_.@][A-Za-z0-9_./@~-]*$").is_match(name) && is_bare_word(name);
    }
    if is_short_option(word) {
        return re!("^[A-Za-z0-9_/=+@~%-]+$").is_match(word) && !word.contains("=~");
    }
    // `@name` is a list of arguments to `PowerShell`, `@types/node` is text.
    if word.starts_with('@') && !re!("^@[A-Za-z][A-Za-z0-9_-]*/").is_match(word) {
        return false;
    }
    // It stands for the home folder in a path that starts with it, and after "=" and ":" in some shells.
    if (word.starts_with('~') && word != "~" && !word.starts_with("~/"))
        || word.contains("=~")
        || word.contains(":~")
    {
        return false;
    }
    let bytes = word.as_bytes();
    let near = |i: usize, back: bool| {
        let i = if back { i.checked_sub(1) } else { Some(i + 1) };
        i.and_then(|i| bytes.get(i)).copied().unwrap_or(b' ')
    };
    // `PowerShell` ends a word after a `]` that starts it.
    !word.starts_with(['=', ',', '\\', '[', ']'])
        && bytes.iter().enumerate().all(|(i, b)| match b {
            b',' => near(i, true).is_ascii_alphanumeric() && near(i, false).is_ascii_alphanumeric(),
            b'\\' => {
                let (before, after) = (near(i, true), near(i, false));
                (before.is_ascii_alphanumeric() || b"_.:-".contains(&before))
                    && (after.is_ascii_alphanumeric() || b"_.*-".contains(&after))
            }
            _ => b.is_ascii_alphanumeric() || b"_-./:=+~@%*?[]".contains(b),
        })
}

/// What may stand before the quoted end of a word.
fn is_prefix(bare: &str) -> bool {
    bare.is_empty()
        || (re!("^[A-Za-z0-9-][A-Za-z0-9_./:=-]*$").is_match(bare)
            && !(is_short_option(bare) && bare.contains(['.', ':'])))
}

/// Text between double quotes that all three pass on as it is written, in the word that starts with `bare`.
fn is_quoted_text(bare: &str, body: &str) -> bool {
    // `PowerShell` leaves the quotes out for a word without a blank, and a batch file reads its words again.
    let kept = body.contains(' ');
    if body.is_empty() || body.ends_with('\\') || body.contains("\\\\") {
        return false;
    }
    if bare.is_empty() && body == "^" {
        return false;
    }
    let text = body.strip_suffix('$').unwrap_or(body);
    text.chars().all(|c| match c {
        '|' | '&' | '<' | '>' | '(' | ')' => kept,
        '$' | '`' | '!' => false,
        ' ' => true,
        c if c.is_ascii() => c.is_ascii_graphic(),
        // A sign can turn into a quote or a dash in a program that reads its words in an old code page.
        c => c.is_alphanumeric(),
    })
}

/// Does cmd replace a `%NAME%` or `%NAME:a=b%` in `line`? The `%` of a format (`%h %s`, `+%Y%m%d`) is text. A name of
/// one or two letters counts too where what cmd puts there can end a quote: outside the quotes of a line that has
/// some, and in a quoted text that holds `| & < > ( )`.
fn holds_cmd_variable(line: &str) -> bool {
    let Some((before, rest)) = line.split_once('%') else {
        return false;
    };
    // Between the first `%` and the last one.
    let Some((inside, _)) = rest.rsplit_once('%') else {
        return false;
    };
    let mut at = before.len();
    inside.split('%').any(|part| {
        let opens = at;
        at += part.len() + 1;
        let name = part.split(':').next().unwrap_or_default();
        let set = name.len() > 2
            || (!name.is_empty() && can_end_a_quote(line, opens))
            || name.starts_with('=')
            || ["cd", "os"].iter().any(|n| name.eq_ignore_ascii_case(n));
        set && !name.contains(crate::jsutil::is_js_ws)
    })
}

/// Is the byte at `at` outside the quotes of a `line` that has some, or in a quoted text with a sign that is one of
/// cmd's outside a quote?
fn can_end_a_quote(line: &str, at: usize) -> bool {
    let mut from = 0;
    for (n, text) in line.split('"').enumerate() {
        let end = from + text.len();
        if at < end {
            return if n % 2 == 1 {
                text.contains(['|', '&', '<', '>', '(', ')'])
            } else {
                line.contains('"')
            };
        }
        from = end + 1;
    }
    false
}
