// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the session routes show: the sidebar's list, search, the Archived group and a transcript
//! (`desktop/sessions.ts`).

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use lucid_session::util::slice_utf16;
use lucid_workspace::agent_folder::plain;
use serde_json::{Map, Value, json};

use super::index::{Index, Transcript, archive_root};
use super::text::{Kind, is_space, messages};

/// The title of a row for a file that holds nothing readable. The TypeScript engine does not list such a file.
pub(super) const DAMAGED_TITLE: &str = "Damaged session file";
/// The title of a row for a file that cannot be read at the moment and never was.
pub(super) const UNREADABLE_TITLE: &str = "Session file can't be read right now";

/// A path as two engines compare it (`norm`).
pub(super) fn norm(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// The folder a list is about.
#[derive(Debug, Clone)]
pub(super) struct Folder {
    norm: String,
    /// The name omp gives the folder of its sessions, the one thing known of a damaged file.
    dir: String,
}

impl Folder {
    pub(super) fn new(cwd: &Path, home: &Path) -> Self {
        Self {
            norm: norm(&cwd.to_string_lossy()),
            dir: omp_session_dir_name(cwd, home, &std::env::temp_dir()),
        }
    }

    pub(super) fn is(&self, scwd: &str) -> bool {
        norm(scwd) == self.norm
    }

    /// Whether `file` ran here, by the form the index keeps.
    fn ran(&self, file: &Transcript) -> bool {
        file.cwd == self.norm
    }
}

/// `path` without `.` and `..`, as `node:path.resolve` leaves it.
fn resolved(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .components()
    {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `path` with the links of its nearest existing ancestor resolved (`canonicalPath`).
fn canonical_path(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut current = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(current) {
            // Windows answers in the `\\?\` form. TypeScript does not name a folder by it, and `?` cannot be in a name.
            let mut real = real
                .into_os_string()
                .into_string()
                .map_or_else(PathBuf::from, |real| plain(real).into());
            real.extend(rest.iter().rev());
            return real;
        }
        match (current.parent(), current.file_name()) {
            (Some(up), Some(name)) => {
                rest.push(name);
                current = up;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The folder omp keeps the sessions of `cwd` in, under its sessions root (`ompSessionDirName`).
pub(super) fn omp_session_dir_name(cwd: &Path, home: &Path, temp: &Path) -> String {
    let target = canonical_path(&resolved(cwd));
    let dashed = |p: &Path| p.to_string_lossy().replace(['/', '\\', ':'], "-");
    for (base, prefix) in [(home, "-"), (temp, "-tmp")] {
        let Ok(below) = target.strip_prefix(canonical_path(&resolved(base))) else {
            continue;
        };
        let below = dashed(below);
        return match below.as_str() {
            "" => prefix.to_owned(),
            _ if prefix.ends_with('-') => format!("{prefix}{below}"),
            _ => format!("{prefix}-{below}"),
        };
    }
    let text = target.to_string_lossy();
    let text = text.strip_prefix(['/', '\\']).unwrap_or(&text);
    format!("--{}--", text.replace(['/', '\\', ':'], "-"))
}

/// Why a row's file cannot be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Closed {
    /// It was read and holds no session.
    Damaged,
    /// The last read of it failed.
    Unreadable,
}

/// One row of a list.
#[derive(Debug, Clone)]
pub(super) struct Row<'a> {
    pub(super) id: &'a str,
    title: &'a str,
    model: &'a str,
    turns: u64,
    pub(super) kind: Kind,
    imported: bool,
    pub(super) closed: Option<Closed>,
    updated_at: f64,
    archived: bool,
    /// What search reads.
    text: &'a str,
}

impl<'a> Row<'a> {
    fn json(&self) -> Map<String, Value> {
        let value = json!({
            "id": self.id,
            "title": self.title,
            "model": self.model,
            "turns": self.turns,
            "kind": self.kind.as_str(),
            "updatedAt": self.updated_at,
        });
        let Value::Object(mut row) = value else {
            unreachable!("an object was written")
        };
        for (name, set) in [
            ("imported", self.imported),
            ("archived", self.archived),
            ("damaged", self.closed == Some(Closed::Damaged)),
            ("unreadable", self.closed == Some(Closed::Unreadable)),
        ] {
            if set {
                row.insert(name.to_owned(), Value::Bool(true));
            }
        }
        row
    }

    /// The row of `file` in a list about `folder`, if it belongs there.
    fn of(file: &'a Transcript, folder: &Folder, place: Place) -> Option<Self> {
        let archived = place == Place::Archive;
        let parsed = &file.parsed;
        let updated_at = file.mtime_ms;
        // A file says where it ran; its folder says it too, for one that does not.
        let by_folder = *file.folder == *folder.dir;
        if let Some(meta) = &parsed.meta {
            return folder.ran(file).then(|| Self {
                id: &meta.id,
                title: &meta.title,
                model: &meta.model,
                turns: meta.turns,
                kind: meta.kind,
                imported: meta.imported,
                closed: file.unreadable.then_some(Closed::Unreadable),
                updated_at,
                archived,
                text: &parsed.text,
            });
        }
        // An empty session that was read is not listed; one that cannot be read may be anything.
        let here = if file.unreadable {
            folder.ran(file) || (file.cwd.is_empty() && by_folder)
        } else {
            parsed.damaged && (folder.ran(file) || by_folder)
        };
        here.then(|| Self {
            id: &file.name,
            title: if file.unreadable {
                UNREADABLE_TITLE
            } else {
                DAMAGED_TITLE
            },
            model: "-",
            turns: 0,
            kind: Kind::Chat,
            imported: false,
            closed: Some(if file.unreadable {
                Closed::Unreadable
            } else {
                Closed::Damaged
            }),
            updated_at,
            archived,
            text: "",
        })
    }
}

/// Which of the two folders a listed file lies in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Sessions,
    Archive,
}

/// The rows of `folder`, newest first.
pub(super) fn rows<'a>(
    files: &'a [Arc<Transcript>],
    folder: &Folder,
    place: Place,
) -> Vec<Row<'a>> {
    files
        .iter()
        .filter_map(|f| Row::of(f, folder, place))
        .collect()
}

/// Which sessions fleet lanes ran, whether to show them, and the ids that stay listed regardless.
#[derive(Debug, Default)]
pub(super) struct SpokeFilter {
    pub(super) spokes: HashMap<String, String>,
    pub(super) show: bool,
    pub(super) keep: HashSet<String>,
}

/// The part of a list that is shown.
struct View {
    rows: Vec<Map<String, Value>>,
    total: usize,
    hidden: usize,
}

impl SpokeFilter {
    /// The first `take` of `items` that show, written by `json` and tagged with their lane, how many show in all and
    /// how many are held back.
    fn view<'a, T>(
        &self,
        items: impl Iterator<Item = T>,
        take: usize,
        id: impl Fn(&T) -> &'a str,
        json: impl Fn(&T) -> Map<String, Value>,
    ) -> View {
        let mut hidden = 0;
        let shown: Vec<T> = items
            .filter(|item| {
                let id = id(item);
                let held = !self.show && self.spokes.contains_key(id) && !self.keep.contains(id);
                hidden += usize::from(held);
                !held
            })
            .collect();
        let rows = shown
            .iter()
            .take(take)
            .map(|item| {
                let mut row = json(item);
                if let Some(name) = self.spokes.get(id(item)) {
                    row.insert("spoke".to_owned(), Value::String(name.clone()));
                }
                row
            })
            .collect();
        View {
            rows,
            total: shown.len(),
            hidden,
        }
    }
}

/// The answer of `/api/sessions` (`listSessions`), before the rows say where they are live.
pub(super) struct Listing {
    pub(super) sessions: Vec<Map<String, Value>>,
    pub(super) ingest: Vec<Value>,
    pub(super) hidden_spokes: usize,
    pub(super) archived: usize,
}

pub(super) fn list(index: &Index, root: &Path, folder: &Folder, filter: &SpokeFilter) -> Listing {
    let active = index.scan(root);
    let all = rows(&active, folder, Place::Sessions);
    let chats = all.iter().filter(|r| r.kind == Kind::Chat);
    let chats = filter.view(chats, 40, |r| r.id, |r| r.json());
    let ingest = all
        .iter()
        .filter(|r| r.kind == Kind::Ingest)
        .take(60)
        .map(|r| Value::Object(r.json()))
        .collect();
    let archive = index.scan(&archive_root(root));
    let archived = rows(&archive, folder, Place::Archive)
        .iter()
        .filter(|r| r.kind == Kind::Chat)
        .count();
    Listing {
        sessions: chats.rows,
        ingest,
        hidden_spokes: chats.hidden,
        archived,
    }
}

/// The Archived group (`archivedSessions`), newest first.
pub(super) fn archived(index: &Index, root: &Path, folder: &Folder) -> Vec<Value> {
    let archive = index.scan(&archive_root(root));
    rows(&archive, folder, Place::Archive)
        .iter()
        .filter(|r| r.kind == Kind::Chat)
        .take(300)
        .map(|r| Value::Object(r.json()))
        .collect()
}

const SEARCH_MAX_TERMS: usize = 8;
const SEARCH_LIMIT: usize = 50;
/// UTF-16 units of text shown before and after a match.
const SNIPPET_BEFORE: usize = 40;
const SNIPPET_AFTER: usize = 100;

fn snippet(text: &str, at: usize, end: usize) -> String {
    let mut before = 0;
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| {
            before += c.len_utf16();
            before <= SNIPPET_BEFORE
        })
        .last()
        .map_or(at, |(i, _)| i);
    let stop = end + slice_utf16(&text[end..], SNIPPET_AFTER).len();
    let shown = text[start..stop]
        .split(is_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let more = |there: bool| if there { "\u{2026}" } else { "" };
    format!("{}{shown}{}", more(start > 0), more(stop < text.len()))
}

/// What a search found (`searchSessions`).
pub(super) struct Search {
    pub(super) hits: Vec<Map<String, Value>>,
    pub(super) total: usize,
    pub(super) hidden_spokes: usize,
}

/// Every chat session of `folder` whose title, model, lane or conversation holds every term of `query`, whatever
/// the case: first those matched by name, then those matched by what was said, each newest first.
pub(super) fn search(
    index: &Index,
    root: &Path,
    folder: &Folder,
    query: &str,
    filter: &SpokeFilter,
) -> Search {
    let lower = query.to_lowercase();
    let mut terms: Vec<&str> = Vec::new();
    for term in lower.split(is_space).filter(|t| !t.is_empty()) {
        if !terms.contains(&term) && terms.len() < SEARCH_MAX_TERMS {
            terms.push(term);
        }
    }
    let found = |hits, total, hidden_spokes| Search {
        hits,
        total,
        hidden_spokes,
    };
    let patterns: Result<Vec<_>, _> = terms
        .iter()
        .map(|t| {
            regex::RegexBuilder::new(&regex::escape(t))
                .case_insensitive(true)
                .build()
        })
        .collect();
    let Ok(patterns) = patterns else {
        return found(Vec::new(), 0, 0);
    };
    if patterns.is_empty() {
        return found(Vec::new(), 0, 0);
    }
    let active = index.scan(root);
    let archive = index.scan(&archive_root(root));
    let mut named = Vec::new();
    let mut said = Vec::new();
    for row in rows(&active, folder, Place::Sessions)
        .into_iter()
        .chain(rows(&archive, folder, Place::Archive))
    {
        if row.kind != Kind::Chat {
            continue;
        }
        let spoke = filter.spokes.get(row.id).map_or("", String::as_str);
        let label = format!("{}\n{}\n{spoke}", row.title, row.model);
        let in_label: Vec<bool> = patterns.iter().map(|p| p.is_match(&label)).collect();
        let Some(first_missing) = in_label.iter().position(|found| !found) else {
            named.push((row, None));
            continue;
        };
        if patterns
            .iter()
            .zip(&in_label)
            .all(|(p, &in_label)| in_label || p.is_match(row.text))
        {
            said.push((row, Some(first_missing)));
        }
    }
    named.append(&mut said);
    let view = filter.view(
        named.into_iter(),
        SEARCH_LIMIT,
        |(row, _)| row.id,
        |(row, missing)| {
            let mut hit = row.json();
            if let Some(m) = missing.and_then(|term| patterns[term].find(row.text)) {
                hit.insert(
                    "snippet".to_owned(),
                    Value::String(snippet(row.text, m.start(), m.end())),
                );
            }
            hit
        },
    );
    found(view.rows, view.total, view.hidden)
}

/// [`file_of`] for many ids, with one look at each folder.
pub(super) fn files_of(index: &Index, root: &Path, ids: &[String]) -> Vec<Option<Arc<Transcript>>> {
    let mut known: HashMap<String, Arc<Transcript>> = HashMap::new();
    for folder in [root.to_path_buf(), archive_root(root)] {
        for file in index.scan(&folder) {
            let meta = file.parsed.meta.as_ref().map(|m| m.id.as_str());
            // Of a file without a session record, the id is the one its name carries.
            let named = file
                .name
                .strip_suffix(".jsonl")
                .and_then(|stem| stem.rsplit_once('_'))
                .filter(|_| meta.is_none() && file.parsed.record_id == file.name)
                .map(|(_, id)| id);
            for id in meta
                .into_iter()
                .chain(named)
                .chain([&*file.name, &*file.parsed.record_id])
            {
                if !known.contains_key(id) {
                    known.insert(id.to_owned(), Arc::clone(&file));
                }
            }
        }
    }
    ids.iter().map(|id| known.get(id).cloned()).collect()
}

/// The file of session `id`: the sessions folder first, then the archive (`sessionFilePath`).
pub(super) fn file_of(index: &Index, root: &Path, id: &str) -> Option<PathBuf> {
    let archive = archive_root(root);
    index
        .quick(id, root)
        .or_else(|| index.quick(id, &archive))
        .or_else(|| index.search_all(id, root))
        .or_else(|| index.search_all(id, &archive))
}

/// A page of a session's messages, the last `limit` of them, all of them for 0 (`sessionMessages`).
pub(super) fn transcript(
    index: &Index,
    root: &Path,
    id: &str,
    limit: usize,
) -> (Map<String, Value>, u64) {
    let content = file_of(index, root, id)
        .and_then(|path| std::fs::read(path).ok())
        .unwrap_or_default();
    let (shown, users) = messages(&String::from_utf8_lossy(&content));
    let total = shown.len();
    let skip = if limit > 0 {
        total.saturating_sub(limit)
    } else {
        0
    };
    let page: Vec<Value> = shown
        .into_iter()
        .skip(skip)
        .map(|m| {
            let mut row = Map::new();
            row.insert(
                "role".to_owned(),
                json!(if m.user { "user" } else { "assistant" }),
            );
            row.insert("text".to_owned(), Value::String(m.text));
            if let Some(turn) = m.turn {
                row.insert("turn".to_owned(), json!(turn));
            }
            if let Some(note) = m.note {
                row.insert("note".to_owned(), Value::String(note));
            }
            Value::Object(row)
        })
        .collect();
    let mut out = Map::new();
    out.insert("messages".to_owned(), Value::Array(page));
    out.insert("total".to_owned(), json!(total));
    out.insert("userTotal".to_owned(), json!(users));
    (out, users)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    #[test]
    fn a_session_is_not_taken_for_one_whose_id_its_name_ends_with() {
        let root = std::env::temp_dir().join(format!("lucid-list-{}", std::process::id()));
        let folder = root.join("-ws");
        fs::create_dir_all(&folder).expect("made");
        let write = |name: &str, id: &str, text: &str| {
            let lines = format!(
                "{{\"type\":\"session\",\"version\":3,\"id\":\"{id}\",\"cwd\":\"/ws\"}}\n{text}\n"
            );
            let path = folder.join(name);
            fs::write(&path, lines).expect("written");
            let file = fs::File::options().write(true).open(path).expect("open");
            let at = UNIX_EPOCH + Duration::from_secs(if text.is_empty() { 2_000 } else { 1_000 });
            file.set_modified(at).expect("dated");
        };
        let said = r#"{"type":"message","message":{"role":"user","content":"hi"}}"#;
        write("2026-01-01_abc.jsonl", "abc", said);
        // Newer, and nothing was said in it.
        write("2026-02-01_notes_abc.jsonl", "notes_abc", "");
        let found = files_of(
            &Index::default(),
            &root,
            &["abc".to_owned(), "notes_abc".to_owned()],
        );
        let names: Vec<_> = found.iter().flatten().map(|f| f.name.clone()).collect();
        fs::remove_dir_all(&root).expect("removed");
        assert_eq!(
            names,
            ["2026-01-01_abc.jsonl", "2026-02-01_notes_abc.jsonl"]
        );
    }
}
