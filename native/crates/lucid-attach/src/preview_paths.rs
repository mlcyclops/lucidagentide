// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which file of a tool call the preview panel opens by itself: `previewOpenPath` and `previewablePath` of
//! `desktop/preview_resolve.ts`. Whoever renders the path checks it again.

use serde_json::Value;

use crate::preview_activity::has_word;

/// The arguments that name the file of a write, in the order they count.
const PATH_KEYS: [&str; 6] = [
    "path",
    "file_path",
    "filePath",
    "filename",
    "file",
    "target",
];
/// What a write shows by itself. Notes, data and pictures only open on request.
const SHOWN: [&str; 4] = ["html", "htm", "svg", "pdf"];

/// Without the quotes an agent may put around a path (`normalizePreviewPath`).
pub fn plain_path(raw: &str) -> &str {
    let mut path = raw.trim();
    while let Some(inner) = ['"', '\'']
        .iter()
        .find_map(|q| path.strip_prefix(*q)?.strip_suffix(*q))
    {
        path = inner.trim();
    }
    path
}

/// The path of the agent's own `preview_open` call.
pub fn preview_open_path<'a>(title: &str, input: &'a Value) -> Option<&'a str> {
    let path = plain_path(input["path"].as_str().unwrap_or_default());
    (has_word(&title.to_lowercase(), "preview_open") && !path.is_empty()).then_some(path)
}

/// The path of a write of a file that is made to be looked at.
pub fn previewable_path<'a>(kind: &str, input: &'a Value) -> Option<&'a str> {
    let kind = kind.to_lowercase();
    if !["write", "edit", "create", "save"]
        .iter()
        .any(|word| has_word(&kind, word))
    {
        return None;
    }
    let mut paths = PATH_KEYS.iter().filter_map(|key| input[*key].as_str());
    let path = paths.find_map(|p| Some(plain_path(p)).filter(|p| !p.is_empty()))?;
    let lower = path.to_lowercase();
    // The ending may have a query or an anchor behind it, which may hold dots of its own.
    let shown = lower.match_indices('.').any(|(at, _)| {
        SHOWN.iter().any(|ending| {
            let rest = lower[at + 1..].strip_prefix(ending);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '#']))
        })
    });
    shown.then_some(path)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_write_of_a_page_opens_and_a_read_or_a_note_does_not() {
        let page = json!({ "path": " '\"out/a.HTML\"' " });
        assert_eq!(previewable_path("edit", &page), Some("out/a.HTML"));
        assert_eq!(previewable_path("Write a file", &page), Some("out/a.HTML"));
        for kind in ["read", "rewrite", ""] {
            assert_eq!(previewable_path(kind, &page), None, "{kind}");
        }
        for (path, shown) in [
            ("a.svg", true),
            ("a.pdf#page=2", true),
            ("a.html?x=1.md", true),
            ("a.html.bak", false),
            ("html", false),
            ("a.md", false),
            ("a.png", false),
            ("", false),
        ] {
            let input = json!({ "path": 5, "file_path": path });
            let got = previewable_path("edit", &input);
            assert_eq!(got.is_some(), shown, "{path}");
        }
    }

    #[test]
    fn preview_open_names_any_file() {
        let note = json!({ "path": "\"notes.md\"" });
        assert_eq!(
            preview_open_path("Preview_Open: notes.md", &note),
            Some("notes.md")
        );
        assert_eq!(preview_open_path("opens a preview", &note), None);
        assert_eq!(
            preview_open_path("preview_open", &json!({ "path": "''" })),
            None
        );
    }
}
