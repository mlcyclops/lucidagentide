// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which engine answers a request: `docs/parity/engine-owners.json`, read by the rules in `docs/parity/README.md`,
//! "Engine owners". `tools/engine_owners.ts` holds the same rules for the TypeScript side.

use std::collections::{BTreeMap, HashSet};

use serde::de::{Deserializer, Error as _};
use serde::{Deserialize, Serialize};

const EMBEDDED: &str = include_str!("../../../../docs/parity/engine-owners.json");

/// Chat, agents and what shares memory with them (`BOUND` in `desktop/engine_owners.ts`).
const BOUND: &str = "center";

/// An engine that can own a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Owner {
    /// `desktop/dev.ts`.
    Typescript,
    /// This program.
    Rust,
}

/// A group of routes and state files that has one owner.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    name: String,
    #[serde(rename = "step")]
    _step: u8,
    owner: Owner,
    routes: Vec<Route>,
    /// `METHOD /path` of requests this program may still ask the TypeScript engine for when it owns the group itself.
    #[serde(default)]
    lent: Vec<String>,
    files: Vec<StateFile>,
}

impl Group {
    /// A `GET` or `POST` of a path without stars that is one of its own routes.
    fn may_lend(&self, lent: &str) -> bool {
        Route::parse(lent).is_some_and(|l| {
            !l.path.contains('*')
                && l.method
                    .as_deref()
                    .filter(|m| ["GET", "POST"].contains(m))
                    .is_some_and(|m| self.routes.iter().any(|r| r.rank(m, &l.path).is_some()))
        })
    }

    /// Its name in the table.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The engine that answers its routes and writes its files.
    pub fn owner(&self) -> Owner {
        self.owner
    }

    /// Whether it has state files. One without them has nothing that two programs could write at once.
    pub fn has_files(&self) -> bool {
        !self.files.is_empty()
    }
}

/// Read only to refuse a table of another shape; passing requests on needs no files.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateFile {
    #[serde(rename = "file")]
    _file: String,
    #[serde(rename = "by")]
    _by: Vec<String>,
}

/// `METHOD /path`. In the path `*` is any run of characters without `/`, and a last `/**` that folder and
/// everything under it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Route {
    /// `None` for `ANY`.
    method: Option<String>,
    path: String,
}

impl<'de> Deserialize<'de> for Route {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text)
            .ok_or_else(|| D::Error::custom(format!("{text:?} is not a \"METHOD /path\" route")))
    }
}

impl Route {
    fn parse(text: &str) -> Option<Self> {
        let (method, path) = text.split_once(' ')?;
        let method = match method {
            "ANY" => None,
            "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" => Some(method.to_owned()),
            _ => return None,
        };
        let known = |b: u8| b.is_ascii_alphanumeric() || b"_.-/*".contains(&b);
        let folder = path.strip_suffix("**").filter(|f| f.ends_with('/'));
        let ok = path.starts_with('/')
            && path.bytes().all(known)
            && !path.contains("//")
            && !folder.unwrap_or(path).contains("**");
        ok.then(|| Self {
            method,
            path: path.to_owned(),
        })
    }

    /// How closely this route names the request, or `None` when it does not match: an exact path before a pattern,
    /// then the pattern with more text before its first `*`, then the method before `ANY`.
    fn rank(&self, method: &str, path: &str) -> Option<(usize, bool)> {
        let named = match self.method.as_deref() {
            None => false,
            Some(m) if m == method => true,
            Some(_) => return None,
        };
        let closeness = match self.path.find('*') {
            None => (self.path == path).then_some(usize::MAX)?,
            Some(star) => covers(&self.path, path).then_some(star)?,
        };
        Some((closeness, named))
    }
}

fn covers(pattern: &str, path: &str) -> bool {
    let (body, deep) = match pattern.strip_suffix("**") {
        Some(folder) => (folder, true),
        None => (pattern, false),
    };
    let Some((before, after)) = body.split_once('*') else {
        return if deep {
            path.starts_with(body)
        } else {
            path == body
        };
    };
    let Some(rest) = path.strip_prefix(before) else {
        return false;
    };
    let after = if deep {
        format!("{after}**")
    } else {
        after.to_owned()
    };
    // Every length the star can take, up to the next `/`.
    let end = rest.find('/').unwrap_or(rest.len());
    (0..=end).any(|at| rest.is_char_boundary(at) && covers(&after, &rest[at..]))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TableFile {
    version: u8,
    groups: Vec<Group>,
}

/// Who owns which route.
#[derive(Debug, Clone)]
pub struct OwnerTable {
    groups: Vec<Group>,
}

impl OwnerTable {
    /// The table this program was built with.
    ///
    /// # Panics
    /// The table in the repository is broken, which a test of this crate finds first.
    pub fn embedded() -> Self {
        Self::from_json(EMBEDDED).expect("the embedded owner table is valid")
    }

    /// Reads a table.
    ///
    /// # Errors
    /// The text is not a table of version 1, has a key, an owner or a route that the rules do not know, or names a
    /// route twice. There is
    /// no fallback: a table that is only half understood must not decide who writes a file.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        let file: TableFile = serde_json::from_str(text)?;
        if file.version != 1 {
            return Err(serde_json::Error::custom(format!(
                "version {} is not known",
                file.version
            )));
        }
        // One route in two groups would have two owners.
        let mut seen = HashSet::new();
        for route in file.groups.iter().flat_map(|g| &g.routes) {
            if !seen.insert(route) {
                return Err(serde_json::Error::custom(format!(
                    "the route {} is there twice",
                    route.path
                )));
            }
        }
        for group in &file.groups {
            if let Some(lent) = group.lent.iter().find(|l| !group.may_lend(l)) {
                return Err(serde_json::Error::custom(format!(
                    "{lent:?} is not a request that the group {:?} can lend",
                    group.name
                )));
            }
        }
        Ok(Self {
            groups: file.groups,
        })
    }

    /// This table with the owners that `text` names, a JSON object from group to owner. Groups it does not name keep
    /// theirs.
    ///
    /// # Errors
    /// The text is not such an object, names a group the table does not have or an owner nobody knows, or gives away
    /// a group the TypeScript engine cannot run without yet.
    pub fn with_owners(&self, text: &str) -> Result<Self, serde_json::Error> {
        let owners: BTreeMap<String, Owner> = serde_json::from_str(text)?;
        let mut table = self.clone();
        for (name, owner) in owners {
            let group = table.groups.iter_mut().find(|g| g.name == name);
            let group = group.ok_or_else(|| {
                serde_json::Error::custom(format!("there is no group {name:?} in the owner table"))
            })?;
            group.owner = owner;
        }
        if table.is_ours(BOUND) {
            return Err(serde_json::Error::custom(format!(
                "the TypeScript engine cannot run without the group {BOUND:?} yet"
            )));
        }
        Ok(table)
    }

    /// Whether this program may ask the TypeScript engine for this request although it owns the group itself. The
    /// request then carries the mark of [`crate::internal::InternalCalls::mark`].
    pub fn is_lent(&self, method: &str, path: &str) -> bool {
        // The other methods of a lent path go with it: that engine answers them as it did while it owned the group.
        let other = !matches!(method, "GET" | "POST");
        let lent = |g: &Group| {
            let mut lent = g.lent.iter().filter_map(|l| l.split_once(' '));
            lent.any(|(m, p)| p == path && (m == method || other))
        };
        self.group_of(method, path).is_some_and(lent)
    }

    /// Whether every group has the same owner in both.
    pub fn same_owners(&self, other: &Self) -> bool {
        let owners = |t: &Self| {
            t.groups
                .iter()
                .map(|g| (g.name.clone(), g.owner))
                .collect::<BTreeMap<_, _>>()
        };
        owners(self) == owners(other)
    }

    /// Whether this program owns the group.
    pub fn is_ours(&self, group: &str) -> bool {
        self.groups
            .iter()
            .any(|g| g.name == group && g.owner == Owner::Rust)
    }

    /// Every group.
    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.iter()
    }

    /// The group a request belongs to: the one place that decides it. `path` is what [`engine_path`] gives. `None`
    /// when no group names it.
    pub fn group_of(&self, method: &str, path: &str) -> Option<&Group> {
        let mut best: Option<((usize, bool), &Group)> = None;
        for group in &self.groups {
            for rank in group.routes.iter().filter_map(|r| r.rank(method, path)) {
                if best.is_none_or(|(b, _)| rank > b) {
                    best = Some((rank, group));
                }
            }
        }
        best.map(|(_, group)| group)
    }

    /// Who answers a request. What belongs to nobody goes to the TypeScript engine, which says that it is not there.
    pub fn owner_of(&self, method: &str, path: &str) -> Owner {
        self.group_of(method, path)
            .map_or(Owner::Typescript, Group::owner)
    }
}

/// The path of a request target (`/path?query`) as the engine reads it, `new URL(req.url).pathname`: `.` and `..`
/// are resolved, `\` is `/`. `None` when that is no URL.
pub fn engine_path(target: &str) -> Option<String> {
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    Some(url.path().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(routes: &str) -> String {
        format!(
            r#"{{ "version": 1, "groups": [{{ "name": "a", "step": 1, "owner": "rust", "routes": [{routes}], "files": [] }}] }}"#
        )
    }

    #[test]
    fn the_embedded_table_is_valid() {
        assert!(
            OwnerTable::embedded()
                .group_of("GET", "/api/guides")
                .is_some(),
            "a route of the table"
        );
        for route in ["/api/incidents", "/api/skills"] {
            assert_eq!(
                OwnerTable::embedded().owner_of("GET", route),
                Owner::Rust,
                "{route}"
            );
        }
        assert_eq!(
            OwnerTable::embedded().owner_of("GET", "/api/usage"),
            Owner::Rust
        );
        assert_eq!(
            OwnerTable::embedded().owner_of("GET", "/api/whisper/status"),
            Owner::Rust
        );
        assert_eq!(
            OwnerTable::embedded().owner_of("GET", "/api/reports"),
            Owner::Rust
        );
    }

    #[test]
    fn what_no_group_names_goes_to_typescript() {
        let t = OwnerTable::from_json(&table(r#""POST /api/one""#)).expect("a valid table");
        assert_eq!(t.owner_of("POST", "/api/one"), Owner::Rust);
        assert_eq!(t.owner_of("GET", "/api/one"), Owner::Typescript);
        assert!(t.group_of("GET", "/api/one").is_none());
    }

    #[test]
    fn a_route_has_one_owner() {
        let twice = |a: &str, b: &str| {
            OwnerTable::from_json(&format!(
                r#"{{ "version": 1, "groups": [
                    {{ "name": "a", "step": 1, "owner": "rust", "routes": ["{a}"], "files": [] }},
                    {{ "name": "b", "step": 1, "owner": "typescript", "routes": ["{b}"], "files": [] }}] }}"#
            ))
        };
        assert!(twice("GET /a", "GET /a").is_err(), "the same route");
        assert!(twice("GET /a", "ANY /a").is_ok(), "the method decides");
        assert!(twice("GET /a", "GET /a/*").is_ok(), "the path decides");
        assert!(
            OwnerTable::from_json(&table(r#""GET /a", "GET /a""#)).is_err(),
            "twice in one group"
        );
    }

    #[test]
    fn owners_can_be_named_beside_the_table() {
        let t = OwnerTable::embedded();
        let given = t
            .with_owners(r#"{ "knowledge": "rust", "usage": "typescript" }"#)
            .expect("groups");
        assert_eq!(given.owner_of("POST", "/api/kb/create"), Owner::Rust);
        assert_eq!(given.owner_of("GET", "/api/usage"), Owner::Typescript);
        assert_eq!(
            given.owner_of("GET", "/api/guides"),
            Owner::Rust,
            "not named, so as in the table"
        );
        assert_eq!(t.owner_of("POST", "/api/kb/create"), Owner::Typescript);
        assert_eq!(t.owner_of("GET", "/api/usage"), Owner::Rust);
        for refused in [
            "",
            "[]",
            r#"{ "skillz": "rust" }"#,
            r#"{ "skills": "nobody" }"#,
            r#"{ "skills": null }"#,
            r#"{ "center": "rust" }"#,
        ] {
            assert!(t.with_owners(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn only_the_listed_requests_are_lent() {
        let t = OwnerTable::embedded();
        assert!(t.is_lent("GET", "/api/memory"));
        assert!(t.is_lent("POST", "/api/usage/limits/report"));
        for method in ["PUT", "DELETE", "PATCH", "HEAD", "OPTIONS"] {
            assert!(t.is_lent(method, "/api/memory"), "{method}");
            assert!(!t.is_lent(method, "/api/usage"), "{method}");
        }
        // The TypeScript engine takes any method there: one this program refused on its own would answer 501 where
        // that engine answers 403 to a wrong token.
        for path in ["tokens", "datasets", "personas"] {
            assert!(t.is_lent("POST", &format!("/api/asksage/{path}")), "{path}");
        }
        for (method, path) in [
            ("POST", "/api/memory"),
            ("GET", "/api/memory/"),
            ("GET", "/api/usage"),
            ("GET", "/api/nobody"),
        ] {
            assert!(!t.is_lent(method, path), "{method} {path}");
        }
    }

    #[test]
    fn a_long_row_of_stars_is_no_hard_question() {
        let t = OwnerTable::from_json(&table(r#""GET /a/*/b/*/c/*.js""#)).expect("a valid table");
        let path = format!("/a/{0}/b/{0}/c/{0}.js", "x".repeat(10_000));
        assert_eq!(t.owner_of("GET", &path), Owner::Rust);
        assert_eq!(
            t.owner_of("GET", &path[..path.len() - 1]),
            Owner::Typescript
        );
    }
}
