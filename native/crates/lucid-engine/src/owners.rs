// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner table: which engine answers which route.
//!
//! ```json
//! { "groups": [{ "name": "guides", "owner": "typescript", "routes": ["/api/guides", "/guides/*"] }] }
//! ```
//!
//! A route is an exact path, or a prefix when it ends in `/*`. Other keys (the state files of a group, notes)
//! are not the front door's business and are ignored.

use serde::Deserialize;

/// An engine that can own a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Owner {
    /// `desktop/dev.ts`.
    Typescript,
    /// This program.
    Rust,
}

#[derive(Debug, Clone, Deserialize)]
struct Group {
    owner: Owner,
    #[serde(default)]
    routes: Vec<String>,
}

/// Who owns which route. The default table is empty: everything belongs to the TypeScript engine.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OwnerTable {
    groups: Vec<Group>,
}

impl OwnerTable {
    /// Reads the table.
    ///
    /// # Errors
    /// The text is not JSON of this shape, or names an owner that does not exist. There is no fallback: a table
    /// that cannot be read must not decide who writes a file.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Who answers `path` (without its query). The one place that decides it. An exact route wins over a
    /// prefix, a longer prefix over a shorter one, and a path in no group is the TypeScript engine's.
    pub fn owner_of(&self, path: &str) -> Owner {
        self.groups
            .iter()
            .flat_map(|g| g.routes.iter().map(|r| (r.as_str(), g.owner)))
            .filter_map(|(route, owner)| match route.strip_suffix('*') {
                Some(prefix) if prefix.ends_with('/') => {
                    path.starts_with(prefix).then_some((prefix.len(), owner))
                }
                _ => (route == path).then_some((usize::MAX, owner)),
            })
            .max_by_key(|(len, _)| *len)
            .map_or(Owner::Typescript, |(_, owner)| owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_typescript_until_the_table_says_otherwise() {
        assert_eq!(
            OwnerTable::default().owner_of("/api/chat"),
            Owner::Typescript
        );
    }

    #[test]
    fn exact_beats_prefix_and_long_beats_short() {
        let t = OwnerTable::from_json(
            r#"{ "version": 1, "groups": [
                { "name": "a", "owner": "rust", "routes": ["/guides/*", "/api/one"], "files": ["x.json"] },
                { "name": "b", "owner": "typescript", "routes": ["/guides/old/*"] },
                { "name": "c", "owner": "rust", "routes": ["/guides/old/kept"] }] }"#,
        )
        .expect("a valid table");
        for (path, owner) in [
            ("/guides/a", Owner::Rust),
            ("/guides/old/a", Owner::Typescript),
            ("/guides/old/kept", Owner::Rust),
            ("/guides", Owner::Typescript),
            ("/guidesx", Owner::Typescript),
            ("/api/one", Owner::Rust),
            ("/api/one/more", Owner::Typescript),
        ] {
            assert_eq!(t.owner_of(path), owner, "{path}");
        }
    }

    #[test]
    fn a_table_that_cannot_be_read_is_an_error() {
        for bad in [
            "",
            "[]",
            "{}",
            r#"{ "groups": [{ "owner": "python", "routes": [] }] }"#,
            r#"{ "groups": [{ "routes": ["/a"] }] }"#,
        ] {
            assert!(OwnerTable::from_json(bad).is_err(), "{bad}");
        }
    }
}
