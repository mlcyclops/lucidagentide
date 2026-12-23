// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two files that tie a linked git worktree to its repository, after one of the two folders moved.
//!
//! The worktree's `.git` file names its record (`gitdir: <repo>/.git/worktrees/<name>`) and the
//! record's `gitdir` file names that `.git` file. A repository's records are whatever its files say, so
//! a pair is rewritten only when the two still name each other across the move; no other file is
//! written, and git is not run.

use std::fs::{self, Permissions};
use std::io;
use std::path::Path;

use crate::agent_folder::{real_path, rebase, replace_file, resolved_key, same_path_key, within};
use crate::fsread::{open_itself, read_open};
use crate::path_rules::{PathRules, resolve};

const MAX_LINE: u64 = 64 * 1024;
const HOST: PathRules = PathRules::HOST;
/// What a worktree's `.git` file starts with.
const GITDIR: &str = "gitdir: ";

/// What a repair did.
#[derive(Default)]
pub(crate) struct Repair {
    /// Worktrees that find their repository again.
    pub(crate) repaired: usize,
    /// Records left as they are, by name. One whose worktree is not there is not counted.
    pub(crate) left: Vec<String>,
}

impl Repair {
    fn note(&mut self, name: String, tied: io::Result<bool>) {
        match tied {
            Ok(true) => self.repaired += 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(false) | Err(_) => self.left.push(name),
        }
    }
}

/// The old folder as it was written and as git, which resolves links, wrote it.
struct Old([String; 2]);

impl Old {
    fn new(from: &str) -> Old {
        Old([
            real_path(from).unwrap_or_else(|_| from.to_owned()),
            from.to_owned(),
        ])
    }
    /// What a relative path in a file of the old folder starts from.
    fn real(&self) -> &str {
        let [real, _] = &self.0;
        real
    }
    fn is(&self, p: &str, inside: &str) -> bool {
        self.0.iter().any(|old| same(p, &format!("{old}{inside}")))
    }
    /// Where `p` is now.
    fn follow(&self, p: &str, to: &str) -> String {
        self.0
            .iter()
            .find(|old| within(p, old, HOST))
            .map_or_else(|| p.to_owned(), |old| rebase(p, old, to, HOST))
    }
}

fn same(a: &str, b: &str) -> bool {
    same_path_key(a, HOST) == same_path_key(b, HOST)
        || matches!((resolved_key(a), resolved_key(b)), (Ok(a), Ok(b)) if a == b)
}

/// One of the two files: a prefix and a path on one line.
struct Line {
    path: String,
    permissions: Permissions,
}

fn read_line(file: &Path, prefix: &str) -> io::Result<Line> {
    let open = open_itself(file)?;
    let permissions = open.metadata()?.permissions();
    let text = read_open(open, MAX_LINE)?;
    let path = std::str::from_utf8(&text)
        .ok()
        .and_then(|text| text.strip_prefix(prefix))
        .map(|path| path.trim_end_matches(['\n', '\r']))
        .filter(|path| !path.is_empty() && !path.contains('\n'))
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(Line {
        path: path.to_owned(),
        permissions,
    })
}

/// Writes `path` into `file` unless `line`, what is there, already says so.
fn write_line(file: &Path, line: Line, prefix: &str, path: &str) -> io::Result<()> {
    // Git writes forward slashes on Windows too.
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    };
    if line.path == path {
        return Ok(());
    }
    let text = format!("{prefix}{path}\n");
    replace_file(file, line.permissions, text.as_bytes())
}

/// `from` was a repository and is now at `to`: its linked worktrees, those inside it included.
pub(crate) fn repair_repository(from: &str, to: &str) -> Repair {
    let mut repair = Repair::default();
    let old = Old::new(from);
    let records = Path::new(to).join(".git").join("worktrees");
    if !fs::symlink_metadata(&records).is_ok_and(|m| m.is_dir()) {
        return repair;
    }
    for entry in fs::read_dir(records).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        match entry.file_name().into_string() {
            Ok(name) => {
                let tied = tie_record(&old, to, &name);
                repair.note(name, tied);
            }
            Err(name) => repair.left.push(name.to_string_lossy().into_owned()),
        }
    }
    repair.left.sort();
    repair
}

/// Whether the worktree of record `name` and the repository, now at `to`, name each other again.
fn tie_record(old: &Old, to: &str, name: &str) -> io::Result<bool> {
    let inside = format!("/.git/worktrees/{name}");
    let record = format!("{to}{inside}");
    let record_file = Path::new(&record).join("gitdir");
    let named = read_line(&record_file, "")?;
    let was = resolve(&format!("{}{inside}", old.real()), &named.path, HOST);
    let now = old.follow(&was, to);
    let (Some(before), Some(tree_file)) = (Path::new(&was).parent(), Path::new(&now).file_name())
    else {
        return Ok(false);
    };
    if tree_file != ".git" {
        return Ok(false);
    }
    let link = read_line(Path::new(&now), GITDIR)?;
    let target = resolve(&before.to_string_lossy(), &link.path, HOST);
    if !old.is(&target, &inside) && !same(&target, &record) {
        return Ok(false);
    }
    write_line(Path::new(&now), link, GITDIR, &record)?;
    write_line(&record_file, named, "", &now)?;
    Ok(true)
}

/// `from` was a linked worktree and is now at `to`: its record in the repository it belongs to.
pub(crate) fn repair_worktree(from: &str, to: &str) -> Repair {
    let mut repair = Repair::default();
    let old = Old::new(from);
    let file = Path::new(to).join(".git");
    let Ok(link) = read_line(&file, GITDIR) else {
        repair.left.push(".git".to_owned());
        return repair;
    };
    let record = resolve(old.real(), &link.path, HOST);
    let name = Path::new(&record)
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let tie = || -> io::Result<bool> {
        let record_file = Path::new(&record).join("gitdir");
        let named = read_line(&record_file, "")?;
        let was = resolve(&record, &named.path, HOST);
        let now = format!("{to}/.git");
        if !old.is(&was, "/.git") && !same(&was, &now) {
            return Ok(false);
        }
        write_line(&record_file, named, "", &now)?;
        write_line(&file, link, GITDIR, &record)?;
        Ok(true)
    };
    let tied = tie();
    repair.note(name, tied);
    repair
}
