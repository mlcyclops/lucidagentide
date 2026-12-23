// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine's report replies. Each is read on the thread the reply lands on; `None` means the call
//! failed or was answered with something else, never that there is nothing.

use std::fmt;

use serde_json::Value as Json;

use crate::areas::EngineError;

/// A reply's JSON: `{ ok, data, error }`. A lone surrogate does not fail it.
pub(super) fn json(reply: Result<String, EngineError>) -> Option<Json> {
    lucid_base::json::parse(&reply.ok()?).ok()
}

/// `data` of a reply the engine did not refuse.
pub(super) fn data(reply: Result<String, EngineError>) -> Option<Json> {
    let mut v = json(reply)?;
    if v["ok"].as_bool() == Some(false) {
        return None;
    }
    let d = v["data"].take();
    (!d.is_null()).then_some(d)
}

fn text(v: &Json) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

/// `s` with every web address in it cut to host and path.
pub(super) fn redacted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        let (authority, after) = tail.split_at(end);
        out.push_str(authority.rsplit_once('@').map_or(authority, |(_, h)| h));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// One candidate repository (`/api/report/repos`).
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Repo {
    pub(super) path: String,
    pub(super) name: String,
    /// The remote as shown.
    pub(super) remote: String,
    pub(super) is_git: bool,
    pub(super) is_github: bool,
    pub(super) last_active: i64,
}

impl fmt::Debug for Repo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Repo")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The repositories and whether `gh` is signed in.
pub(super) fn repos(data: &Json) -> Option<(Vec<Repo>, bool)> {
    let list = data["repos"].as_array()?;
    let out = list
        .iter()
        .filter_map(|r| {
            let path = r["path"].as_str().filter(|p| !p.is_empty())?.to_owned();
            Some(Repo {
                path,
                name: text(&r["name"]),
                remote: redacted(r["remoteUrl"].as_str().unwrap_or_default()),
                is_git: r["isGit"].as_bool().unwrap_or(true),
                is_github: r["isGitHub"].as_bool().unwrap_or(false),
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    reason = "an epoch time, only compared"
                )]
                last_active: r["lastActive"].as_f64().unwrap_or_default() as i64,
            })
        })
        .collect();
    Some((out, data["ghAuth"].as_bool().unwrap_or(false)))
}

/// A report in the list: a loop's After-Action Report or a saved brief.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Aar,
    Brief,
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Aar => "aar",
            Self::Brief => "brief",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) kind: Kind,
    pub(super) rel: String,
    pub(super) title: String,
    pub(super) role: String,
    /// The local date and time, formatted once.
    pub(super) when: String,
}

pub(super) fn entries(data: &Json) -> Option<Vec<Entry>> {
    Some(
        data.as_array()?
            .iter()
            .filter_map(|r| {
                let kind = match r["kind"].as_str()? {
                    "aar" => Kind::Aar,
                    "brief" => Kind::Brief,
                    _ => return None,
                };
                Some(Entry {
                    kind,
                    rel: r["rel"].as_str()?.to_owned(),
                    title: text(&r["title"]),
                    role: text(&r["role"]),
                    when: when(r["updatedAt"].as_f64()),
                })
            })
            .take(80)
            .collect(),
    )
}

/// `new Date(ms).toLocaleString()` in US form; empty without a time.
fn when(ms: Option<f64>) -> String {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "milliseconds since 1970"
    )]
    let Some(ms) = ms.filter(|m| *m > 0.0).map(|m| m as i64) else {
        return String::new();
    };
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| String::new(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-m/%-d/%Y, %-I:%M:%S %p")
                .to_string()
        },
    )
}

/// The counts line over a generated brief: `3 commits · 1 PRs merged · ...`.
pub(super) fn counts(data: &Json) -> Vec<(String, u64)> {
    const ORDER: [&str; 7] = [
        "commits",
        "PRs merged",
        "shipped",
        "loadBearing",
        "techDebt",
        "decisions",
        "risks",
    ];
    ORDER
        .iter()
        .filter_map(|k| Some(((*k).to_owned(), data.get(*k)?.as_u64()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_shown_as_host_and_path() {
        assert_eq!(
            redacted("fatal: 'https://u:tok@host.test/a@b.git' not found"),
            "fatal: 'https://host.test/a@b.git' not found"
        );
        assert_eq!(redacted("git@host.test:a/b.git"), "git@host.test:a/b.git");
    }

    #[test]
    fn a_lone_surrogate_does_not_lose_the_list() {
        let v = data(Ok(
            r#"{"ok":true,"data":[{"kind":"brief","rel":"1.md","title":"a \ud800 b"}]}"#.to_owned(),
        ));
        assert_eq!(v.and_then(|v| entries(&v)).map(|e| e.len()), Some(1));
    }
}
