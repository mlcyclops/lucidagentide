// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The addresses a call names: which arguments of which tool hold a place, and which of those
//! places are not on this machine. Text only; nothing is opened and omp's path syntax is not
//! rebuilt. What cannot be read counts as an address nobody knows, so it asks.

use serde_json::Value;

/// The arguments that name a place, by tool. `i`, a pattern and the new text of a file are none.
const PLACES: [(&str, &[&str]); 8] = [
    ("read", &["path"]),
    ("grep", &["path", "paths"]),
    ("ast_grep", &["path"]),
    ("find", &["path"]),
    ("glob", &["path", "pattern"]),
    ("write", &["path"]),
    ("edit", &["path", "paths", "rename", "input", "_input"]),
    ("ast_edit", &["paths"]),
];
/// For a tool that is not in the table.
const OTHER: &[&str] = &["path", "paths"];

/// omp's own addresses: they stay on this machine, or go to a server the user set up.
const LOCAL: [&str; 18] = [
    "agent",
    "attachment",
    "cfg",
    "conflict",
    "git",
    "help",
    "history",
    "local",
    "mcp",
    "memory",
    "omp",
    "out",
    "proc",
    "rule",
    "security",
    "session",
    "skill",
    "vault",
];

/// An address outside this machine, as a call gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Address {
    /// To be judged by the network rules.
    Site(String),
    /// Nobody can tell where it goes.
    Unreadable(String),
}

fn scheme_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')
}

/// What may stand before a bare `www.`.
fn opens_a_word(before: Option<char>) -> bool {
    before.is_none_or(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '\u{feff}' | ';' | ',' | '"' | '\'' | '`' | '(' | '[' | '{'
            )
    })
}

fn starts_with(bytes: &[u8], word: &[u8]) -> bool {
    bytes.len() >= word.len() && bytes[..word.len()].eq_ignore_ascii_case(word)
}

/// Where an address begins: a scheme with `://`, `http:/` and `https:/` as omp reads them, and a
/// bare `www.`.
fn starts(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        if !bytes[at].is_ascii_alphabetic() {
            at += 1;
            continue;
        }
        let run = bytes[at..].iter().take_while(|b| scheme_char(**b)).count();
        let end = at + run;
        if bytes[end..].starts_with(b"://") {
            out.push(at);
            at = end + 3;
        } else if bytes[end..].starts_with(b":/")
            && let Some(word) = [&b"https"[..], b"http"]
                .into_iter()
                .find(|w| run >= w.len() && bytes[end - w.len()..end].eq_ignore_ascii_case(w))
        {
            out.push(end - word.len());
            at = end + 2;
        } else if starts_with(&bytes[at..], b"www.") && opens_a_word(text[..at].chars().next_back())
        {
            out.push(at);
            at += 4;
        } else {
            at = end;
        }
    }
    out
}

/// A name omp shows in place of a secret value; the tool runs with the value.
fn names_a_secret(text: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices("$$").any(|(at, _)| {
        let rest = &text[at + 2..];
        let name = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let rest = &rest[name..];
        let rest = match rest.strip_prefix(':') {
            Some(tail) if tail.starts_with(word) => &tail[1..],
            _ => rest,
        };
        name > 0 && rest.starts_with("$$")
    })
}

/// The addresses in one text that are not on this machine.
pub(super) fn addresses(text: &str) -> Vec<Address> {
    if names_a_secret(text) {
        return vec![Address::Unreadable(text.to_owned())];
    }
    let starts = starts(text);
    if starts.is_empty() {
        // A scheme this reading does not know as one.
        let odd = text.contains("://");
        return odd
            .then(|| Address::Site(text.to_owned()))
            .into_iter()
            .collect();
    }
    let mut out: Vec<Address> = Vec::new();
    for (i, from) in starts.iter().enumerate() {
        let to = starts.get(i + 1).copied().unwrap_or(text.len());
        let address = text[*from..to].trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, ';' | ',' | '"' | '\'' | '`')
        });
        let scheme = address.split_once("://").map_or("", |(s, _)| s);
        let local = LOCAL.iter().any(|l| l.eq_ignore_ascii_case(scheme))
            || ["file:///", "file://localhost/"]
                .iter()
                .any(|p| starts_with(address.as_bytes(), p.as_bytes()));
        let address = Address::Site(address.to_owned());
        if !local && !out.contains(&address) {
            out.push(address);
        }
    }
    out
}

/// The file a line of patch text names, when it names one.
fn patch_file(line: &str) -> Option<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let lead = line.find(word).unwrap_or(line.len());
    if line[..lead].chars().count() <= 16 {
        let body = &line[lead..];
        for mark in [
            "Add File:",
            "Update File:",
            "Delete File:",
            "Move to:",
            "open ",
        ] {
            if starts_with(body.as_bytes(), mark.as_bytes()) {
                return Some(&body[mark.len()..]);
            }
        }
        // An address by itself; a web page is left out by the caller.
        if starts(body).first() == Some(&0) {
            return Some(body);
        }
    }
    let rest = line.trim_start();
    (line[..line.len() - rest.len()].chars().count() <= 16)
        .then(|| rest.strip_prefix(['[', '\u{b6}']))
        .flatten()
}

fn web(address: &Address) -> bool {
    matches!(address, Address::Site(a) if starts_with(a.as_bytes(), b"http:")
        || starts_with(a.as_bytes(), b"https:") || starts_with(a.as_bytes(), b"www."))
}

fn add(key: &str, value: &Value, out: &mut Vec<Address>) {
    let text = match value {
        Value::Array(list) => return list.iter().for_each(|v| add(key, v, out)),
        Value::String(text) => text,
        _ => return,
    };
    if matches!(key, "input" | "_input") {
        // Patch text: its file lines only, and an edit opens no web page.
        let files = text.lines().filter_map(patch_file);
        out.extend(files.flat_map(addresses).filter(|a| !web(a)));
        return;
    }
    // omp reads a text that is a JSON list as its entries, so they count too.
    let from = out.len();
    if text.trim_start().starts_with('[')
        && let Ok(list @ Value::Array(_)) = serde_json::from_str::<Value>(text)
    {
        add(key, &list, out);
    }
    if out.len() == from {
        out.extend(addresses(text));
    }
}

fn walk(keys: &[&str], value: &Value, out: &mut Vec<Address>) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                if keys.contains(&key.as_str()) {
                    add(key, value, out);
                } else {
                    walk(keys, value, out);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|v| walk(keys, v, out)),
        _ => {}
    }
}

/// Every address outside this machine that a call of `tool` names, at any depth of its arguments.
pub(super) fn named(tool: &str, arguments: &Value) -> Vec<Address> {
    let keys = PLACES
        .iter()
        .find(|(name, _)| *name == tool)
        .map_or(OTHER, |(_, keys)| keys);
    let mut out = Vec::new();
    walk(keys, arguments, &mut out);
    out.dedup();
    out
}

/// The site whose rules decide about `address`: `pr://`, `issue://` and `mr://` read a forge, the
/// one they name or the one omp takes. An odd host stays as it is, and asks.
pub(super) fn site(address: &str) -> String {
    let Some((scheme, rest)) = address.split_once("://") else {
        return address.to_owned();
    };
    let gitlab = scheme.eq_ignore_ascii_case("mr");
    if !gitlab && !scheme.eq_ignore_ascii_case("pr") && !scheme.eq_ignore_ascii_case("issue") {
        return address.to_owned();
    }
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = rest.split('/');
    let first = parts.next().unwrap_or_default();
    let more: Vec<&str> = parts.filter(|p| !p.is_empty()).collect();
    let (host, port) = first.split_once(':').unwrap_or((first, "0"));
    let plain = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        && port.bytes().all(|b| b.is_ascii_digit())
        && !port.is_empty();
    if !plain {
        return address.to_owned();
    }
    let digit =
        |part: Option<&&str>| part.is_some_and(|p| p.starts_with(|c: char| c.is_ascii_digit()));
    let names_a_host = if gitlab {
        more.first().is_some_and(|p| *p != "diff")
    } else {
        first.contains('.') || digit(more.get(2))
    };
    if names_a_host {
        format!("https://{first}/")
    } else if gitlab {
        "https://gitlab.com/".to_owned()
    } else {
        "https://github.com/".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sites(text: &str) -> Vec<String> {
        addresses(text)
            .into_iter()
            .map(|a| match a {
                Address::Site(s) => s,
                Address::Unreadable(s) => format!("?{s}"),
            })
            .collect()
    }

    #[test]
    fn a_file_is_no_address_and_a_site_is_one_however_it_is_written() {
        for file in [
            "src/a.rs",
            "/etc/hosts",
            "C:\\x\\y.txt",
            "awww.txt",
            "a/www.txt",
            "~/x",
            "mailto:a@b",
        ] {
            assert_eq!(sites(file), [] as [&str; 0], "{file}");
        }
        assert_eq!(sites("https://a.example/x"), ["https://a.example/x"]);
        assert_eq!(sites("HTTPS:/a.example"), ["HTTPS:/a.example"]);
        assert_eq!(sites(" www.a.example/x "), ["www.a.example/x"]);
        assert_eq!(sites("xhttp:/a.example"), ["http:/a.example"]);
        assert_eq!(sites("ssh://h/x; ftp://g/y"), ["ssh://h/x", "ftp://g/y"]);
        // A scheme that begins with no letter is still a place nobody knows.
        assert_eq!(sites("1://x"), ["1://x"]);
    }

    #[test]
    fn omps_own_addresses_and_local_files_stay_out() {
        for local in [
            "skill://a/b",
            "LOCAL://x.md",
            "file:///etc/hosts",
            "file://localhost/x",
            "mcp://s/r",
        ] {
            assert_eq!(sites(local), [] as [&str; 0], "{local}");
        }
        assert_eq!(sites("file://other.example/x"), ["file://other.example/x"]);
        assert_eq!(sites("skill://a https://b.example"), ["https://b.example"]);
    }

    #[test]
    fn a_name_that_stands_for_a_secret_cannot_be_read() {
        assert_eq!(sites("https://$$TOKEN$$/x"), ["?https://$$TOKEN$$/x"]);
        assert_eq!(sites("$$HOST:u$$"), ["?$$HOST:u$$"]);
        assert_eq!(sites("a $$ b $$ c"), [] as [&str; 0]);
    }

    #[test]
    fn only_the_arguments_that_name_a_place_are_read() {
        let found = |tool: &str, arguments: Value| -> Vec<String> {
            named(tool, &arguments)
                .into_iter()
                .map(|a| format!("{a:?}"))
                .collect()
        };
        let none: [&str; 0] = [];
        // The note, a pattern and the new text name no place.
        let quiet = json!({ "path": "a.txt", "content": "see https://a.example", "i": "https://b.example" });
        assert_eq!(found("write", quiet), none);
        assert_eq!(
            found(
                "grep",
                json!({ "pattern": "https://a.example", "path": "src" })
            ),
            none
        );
        assert_eq!(
            found("read", json!({ "path": "https://a.example" })).len(),
            1
        );
        assert_eq!(
            found("glob", json!({ "pattern": "https://a.example/*" })).len(),
            1
        );
        // At any depth, and a list written as text.
        assert_eq!(
            found("grep", json!({ "paths": ["a", "www.a.example"] })).len(),
            1
        );
        assert_eq!(
            found("read", json!({ "path": "[\"a\", \"https://a.example\"]" })).len(),
            1
        );
        assert_eq!(
            found("ast_edit", json!({ "ops": [{ "paths": ["pr://o/r/1"] }] })).len(),
            1
        );
        // A tool that is not in the table is read by `path` and `paths`.
        assert_eq!(found("delete", json!({ "path": "ssh://h/x" })).len(), 1);
    }

    #[test]
    fn patch_text_counts_by_its_file_lines() {
        let patch = "*** Begin Patch\n*** Update File: pr://o/r/1\n+see https://a.example\n*** Add File: b.txt\n";
        let found = named("edit", &json!({ "input": patch }));
        assert_eq!(found, [Address::Site("pr://o/r/1".into())]);
        let tagged = named("edit", &json!({ "_input": "  [ssh://h/x#ab]\n+text" }));
        assert_eq!(tagged.len(), 1);
    }

    #[test]
    fn a_forge_address_is_judged_as_its_host() {
        for (address, host) in [
            ("pr://o/r/1", "https://github.com/"),
            ("issue://o/r", "https://github.com/"),
            ("pr://git.example.com/o/r/1", "https://git.example.com/"),
            ("pr://host/o/r/1", "https://host/"),
            (
                "mr://gitlab.example.com/g/p/1",
                "https://gitlab.example.com/",
            ),
            ("mr://", "https://gitlab.com/"),
            ("MR://diff", "https://gitlab.com/"),
            ("pr://a@b/o/r", "pr://a@b/o/r"),
            ("https://a.example/x", "https://a.example/x"),
        ] {
            assert_eq!(site(address), host, "{address}");
        }
    }
}
