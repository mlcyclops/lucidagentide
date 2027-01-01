// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Whether a call changes the files that decide what the agent may do: LUCID's own settings and those of omp. The
//! sandbox leaves the home folder open, so a person is asked, whatever else is allowed (`harness/omp/own_settings.ts`).
//!
//! A command is read as text. One that hides the name of the file is not found here; it is rated as any other.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::places::patch_file;
use crate::util::js_trim;

/// For the person and for the agent.
pub(super) const CHANGES_SETTINGS: &str = "it changes the settings of LUCID or of the agent";

/// LUCID's, wherever they are.
const LUCIDS: [&str; 4] = [
    "lucid-exec.json",
    "lucid-egress.json",
    "lucid-whitelist.json",
    "lucid-gui.json",
];
/// Others, in a folder `.omp` or in the agent's folder below one.
const OTHERS: [&str; 4] = ["config.yml", "config.yaml", "settings.json", "gui.json"];
/// The arguments that name what a tool changes.
const PLACES: [&str; 7] = [
    "path",
    "paths",
    "rename",
    "file_path",
    "destination",
    "input",
    "_input",
];

fn is_own(path: &str) -> bool {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let mut up = path.split('/').filter(|p| !matches!(*p, "" | ".")).rev();
    let name = up.next().unwrap_or_default();
    if LUCIDS.contains(&name) {
        return true;
    }
    let folder = up.next().unwrap_or_default();
    (OTHERS.contains(&name)
        || name
            .strip_prefix("lucid-")
            .and_then(|n| n.strip_suffix(".json"))
            .is_some())
        && (folder == ".omp" || (folder == "agent" && up.any(|p| p == ".omp")))
}

/// The file itself, also when a part of the way to it is a link.
fn real(path: &str, folder: &Path) -> PathBuf {
    let path = path.strip_prefix("file://").unwrap_or(path);
    let path = match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => folder.join(path),
    };
    path.canonicalize().unwrap_or_else(|_| {
        let parent = path.parent().and_then(|p| p.canonicalize().ok());
        match (parent, path.file_name()) {
            (Some(parent), Some(name)) => parent.join(name),
            _ => path,
        }
    })
}

fn named(key: &str, value: &Value, own: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::Array(list) => list.iter().any(|v| named(key, v, own)),
        // Patch text: its file lines only.
        Value::String(text) if key.ends_with("input") => {
            text.lines().filter_map(patch_file).any(|file| {
                let file = file.split('#').next().unwrap_or_default();
                own(js_trim(js_trim(file).trim_end_matches(']')))
            })
        }
        Value::String(text) => own(js_trim(text)),
        _ => false,
    }
}

/// Whether a tool that changes files gets to one of them with these arguments. It works in `folder`.
pub(super) fn changed_by(arguments: &Value, folder: &Path) -> bool {
    let own = |path: &str| {
        !path.is_empty() && (is_own(path) || is_own(&real(path, folder).to_string_lossy()))
    };
    PLACES.iter().any(|key| named(key, &arguments[*key], &own))
}

/// Whether a command or a piece of code names one of them.
pub(super) fn named_in(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let pattern = |from: usize| {
        let word = text[from..].split(|c: char| c.is_whitespace() || matches!(c, '"' | '\''));
        word.into_iter()
            .next()
            .is_some_and(|w| w.contains(['*', '?', '{']))
    };
    LUCIDS.iter().any(|name| text.contains(name))
        || text.contains(".omp")
            && (OTHERS.iter().any(|name| text.contains(name)) || text.contains("lucid-"))
        || text.match_indices(".omp").any(|(at, _)| pattern(at))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The same cases as `harness/omp/own_settings.test.ts`.
    #[test]
    fn the_settings_are_found_by_name_by_folder_and_behind_a_link() {
        let cases = include_str!("../../../../../harness/omp/own_settings_cases.json");
        let cases: Value = serde_json::from_str(cases).expect("JSON");
        for case in cases["files"].as_array().expect("a list") {
            let (own, arguments) = (&case[0], &case[1]);
            let found = changed_by(arguments, Path::new("/ws"));
            assert_eq!(json!(found), *own, "{arguments}");
        }
        for case in cases["commands"].as_array().expect("a list") {
            let text = case[1].as_str().expect("a text");
            assert_eq!(json!(named_in(text)), case[0], "{text}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_hides_nothing() {
        let root = std::env::temp_dir().join(format!("lucid-own-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".omp/agent")).expect("made");
        std::os::unix::fs::symlink(root.join(".omp"), root.join("notes")).expect("a link");
        std::os::unix::fs::symlink(root.join(".omp/lucid-exec.json"), root.join("a.txt"))
            .expect("a link");
        std::fs::write(root.join(".omp/lucid-exec.json"), "{}").expect("written");
        let changes = |path: &str| changed_by(&json!({ "path": path }), &root);
        let found = [
            changes("notes/config.yml"),
            changes("a.txt"),
            changes("b.txt"),
            changes("config.yml"),
        ];
        std::fs::remove_dir_all(&root).expect("removed");
        assert_eq!(found, [true, true, false, false]);
    }
}
