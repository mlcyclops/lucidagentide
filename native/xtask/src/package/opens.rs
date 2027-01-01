// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the engine opens by path is in the package. Bun follows imports, so a missing one stops the build by itself;
//! a file that is read or started by its name does not. This reads those names from the engine's sources.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// The folders a name is read from, besides the folder of the file that names it.
const BASES: [&str; 3] = ["", "desktop", "desktop/renderer"];

/// The string literals of `line`, each with the text since the one before.
fn literals<'a>(line: &'a str, quotes: &[char]) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find(quotes) {
        let after = &rest[open + 1..];
        let Some(close) = after.find(&rest[open..=open]) else {
            break;
        };
        out.push((&rest[..open], &after[..close]));
        rest = &after[close + 1..];
    }
    out
}

/// What a line names: paths, and the parts it looks up in `resources`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Named {
    paths: Vec<String>,
    resources: Vec<String>,
}

fn is_resources(ident: &str) -> bool {
    let name = ident.rsplit('.').next().unwrap_or(ident);
    let name = name.to_ascii_lowercase();
    ["resources", "resourcespath", "resources_path"].contains(&name.as_str())
}

/// The names of `line`. Arguments of one `join` are one path; `quotes` are the characters that open a string.
fn named(line: &str, quotes: &[char]) -> Named {
    let mut out = Named::default();
    let code = line.trim_start();
    if ["//", "*", "/*"].iter().any(|c| code.starts_with(c)) {
        return out;
    }
    let call = ["join(", "resolve(", "new URL("]
        .iter()
        .any(|c| line.contains(c));
    let mut chain: Vec<&str> = Vec::new();
    let mut end = |chain: &mut Vec<&str>| {
        if chain.len() > 1 || call || chain.iter().any(|p| p.contains('/')) {
            out.paths.push(chain.join("/"));
        }
        chain.clear();
    };
    for (between, text) in literals(line, quotes) {
        // What an import names, Bun follows.
        let imported = ["from", "import", "import("]
            .iter()
            .any(|w| between.trim_end().ends_with(w));
        if imported {
            continue;
        }
        // `${resources}/name/…`
        if let Some((ident, after)) = text.strip_prefix("${").and_then(|t| t.split_once("}/"))
            && is_resources(ident)
        {
            let name = after.split('/').next().unwrap_or_default();
            out.resources.push(name.to_owned());
            continue;
        }
        // `join(resources, "name", …)`
        if let Some((_, args)) = between.rsplit_once("join(")
            && args.trim().strip_suffix(',').is_some_and(is_resources)
        {
            out.resources.push(text.to_owned());
        }
        if !matches!(between.trim(), "," | ").join(") && !chain.is_empty() {
            end(&mut chain);
        }
        if !text.is_empty() && !text.contains(['$', '{', ' ', '\\', ':']) {
            chain.push(text);
        }
    }
    if !chain.is_empty() {
        end(&mut chain);
    }
    out
}

/// `path` from `base`, without `.` and `..`; `None` when it leads out of the repository.
fn normal(base: &str, path: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for part in base.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            p => out.push(p),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

/// What the sources name.
#[derive(Debug, Default)]
pub(super) struct Opened {
    /// The files git tracks, paths from the repository: a name is one of these or a folder of them, whatever else
    /// lies in the checkout.
    tracked: BTreeSet<String>,
    /// Files and folders of the repository, each with a place that names it.
    pub(super) paths: BTreeMap<String, String>,
    /// Parts of `resources`, the same way, as `resources/<name>`.
    pub(super) resources: BTreeMap<String, String>,
}

impl Opened {
    pub(super) fn new(tracked: BTreeSet<String>) -> Self {
        Self {
            tracked,
            ..Self::default()
        }
    }

    fn has(&self, path: &str) -> bool {
        let inside = format!("{path}/");
        self.tracked.contains(path)
            || path.contains('/')
                && self
                    .tracked
                    .range(inside.clone()..)
                    .next()
                    .is_some_and(|f| f.starts_with(&inside))
    }

    /// Reads `source`, the text of `file`, a path from the repository. A Rust file is read up to its tests.
    pub(super) fn read(&mut self, file: &str, source: &str) {
        let rust = Path::new(file).extension().is_some_and(|e| e == "rs");
        // In Rust `'` is a lifetime or one character.
        let quotes: &[char] = if rust { &['"'] } else { &['"', '\'', '`'] };
        let own = file.rsplit_once('/').map_or("", |(dir, _)| dir);
        for (number, line) in source.lines().enumerate() {
            if rust && line.trim_start().starts_with("#[cfg(test)]") {
                break;
            }
            let named = named(line, quotes);
            let place = || format!("{file}:{}", number + 1);
            for name in named.resources {
                self.resources
                    .entry(format!("resources/{name}"))
                    .or_insert_with(place);
            }
            for path in named.paths {
                // A lone "/" or ".." names no file.
                if path.split('/').all(|p| ["", ".", ".."].contains(&p)) {
                    continue;
                }
                let found = std::iter::once(own)
                    .chain(BASES)
                    .filter_map(|base| normal(base, &path))
                    .find(|p| self.has(p));
                // The programs are built from `native/`; no package has it.
                if let Some(found) = found.filter(|p| !p.starts_with("native/")) {
                    self.paths.entry(found).or_insert_with(place);
                }
            }
        }
    }

    /// Reads each of `files` of `repo` that is not in `read` yet.
    pub(super) fn read_files<'a>(
        &mut self,
        repo: &Path,
        files: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), String> {
        for file in files {
            let source = fs::read(repo.join(file)).map_err(|e| format!("{file}: {e}"))?;
            self.read(file, &String::from_utf8_lossy(&source));
        }
        Ok(())
    }

    /// Fails with each name the package in `resources` does not hold and `elsewhere` does not list.
    pub(super) fn check(
        &self,
        resources: &Path,
        elsewhere: &BTreeSet<String>,
    ) -> Result<(), String> {
        let in_repo = self
            .paths
            .iter()
            .map(|(p, at)| (p, resources.join("repo").join(p), at));
        let parts = self.resources.iter().map(|(p, at)| {
            let name = p.strip_prefix("resources/").unwrap_or(p);
            (p, resources.join(name), at)
        });
        let missing: Vec<String> = in_repo
            .chain(parts)
            .filter(|(name, held, _)| !elsewhere.contains(*name) && !held.exists())
            .map(|(name, _, at)| format!("{at}: {name}"))
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "the engine opens what the package does not hold (add it to parts.json, or say in `opened_elsewhere` why not):\n{}",
                missing.join("\n")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(line: &str) -> Vec<String> {
        named(line, &['"', '\'', '`']).paths
    }

    #[test]
    fn the_arguments_of_a_join_are_one_path() {
        assert_eq!(
            paths(r#"const T = join(REPO_DIR, "templates", "agents");"#),
            ["templates/agents"]
        );
        assert_eq!(
            paths(r#"new URL("./whistle_worker.ts", import.meta.url)"#),
            ["./whistle_worker.ts"]
        );
        assert_eq!(paths(r#"repo.join("harness").join("kb")"#), ["harness/kb"]);
        assert_eq!(
            paths(r#"import { a } from "./a.ts";"#),
            Vec::<String>::new()
        );
        assert_eq!(paths(r#"log("README.md");"#), Vec::<String>::new());
        assert_eq!(paths(r#"// join(x, "a/b")"#), Vec::<String>::new());
    }

    #[test]
    fn a_part_of_resources_is_named_by_join_or_by_text() {
        for line in [
            r#"candidates.push(join(io.resourcesPath, "whistle"));"#,
            "const bundled = `${io.resourcesPath}/whistle/${exe}`;",
        ] {
            assert_eq!(named(line, &['"', '`']).resources, ["whistle"], "{line}");
        }
    }

    #[test]
    fn what_is_opened_and_not_packed_is_named_with_its_place() {
        let resources = std::env::temp_dir().join(format!("lucid-opens-{}", std::process::id()));
        let _ = fs::remove_dir_all(&resources);
        fs::create_dir_all(resources.join("repo/desktop")).expect("folder");
        let tracked = ["desktop/worker.ts", "templates/agents/a.json"];
        let mut opened = Opened::new(tracked.map(str::to_owned).into());
        opened.read(
            "desktop/dev.ts",
            "a(join(HERE, \"worker.ts\"));\nb(join(REPO, \"templates\", \"agents\"));\nc(join(resources, \"whisper\"));",
        );
        let why = opened
            .check(&resources, &BTreeSet::new())
            .expect_err("nothing is packed");
        for place in [
            "desktop/dev.ts:1: desktop/worker.ts",
            "desktop/dev.ts:2: templates/agents",
            "desktop/dev.ts:3: resources/whisper",
        ] {
            assert!(why.contains(place), "{why}");
        }
        fs::write(resources.join("repo/desktop/worker.ts"), "").expect("file");
        fs::create_dir_all(resources.join("repo/templates/agents")).expect("folder");
        let elsewhere = BTreeSet::from(["resources/whisper".to_owned()]);
        opened
            .check(&resources, &elsewhere)
            .expect("all there or listed");
        fs::remove_dir_all(&resources).expect("remove");
    }
}
