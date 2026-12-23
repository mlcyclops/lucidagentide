// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two files that tie a linked git worktree to its repository, and what a folder change does to
//! them.
//!
//! The worktree's `.git` file names its record (`gitdir: <repo>/.git/worktrees/<name>`) and the
//! record's `gitdir` file names that `.git` file. A repository's records are whatever its files say, so
//! a pair is rewritten only when the two still name each other across the move; no other file is
//! written, and git is not run.

use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::io;
use std::path::Path;

use crate::agent_folder::{real_path, rebase, replace_file, resolved_key, same_path_key, within};
use crate::fsread::{open_itself, read_open, read_text};
use crate::path_rules::{PathRules, is_absolute, resolve};
use crate::repo_fs::parse_git_config;

const MAX_LINE: u64 = 64 * 1024;
/// The largest git settings file that is looked at.
const MAX_CONFIG: u64 = 16 * 1024 * 1024;
const HOST: PathRules = PathRules::HOST;
/// What a worktree's `.git` file starts with.
const GITDIR: &str = "gitdir: ";

/// What a repair did.
#[derive(Default)]
pub(crate) struct Repair {
    /// Pairs that name each other again.
    pub(crate) repaired: usize,
    /// The folders of worktrees and submodules that were left as they are and may not work from their
    /// place; a record that names no worktree is given by its own path. Sorted, each once.
    pub(crate) left: Vec<String>,
}

/// `p` with its `from` prefix replaced by `to`; `None` when it is not in `from`. On POSIX a backslash
/// is a character of a name.
fn replant(p: &str, from: &str, to: &str) -> Option<String> {
    match HOST {
        PathRules::Posix => p
            .strip_prefix(from)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            .map(|rest| format!("{to}{rest}")),
        PathRules::Windows => within(p, from, HOST).then(|| rebase(p, from, to, HOST)),
    }
}

fn same(a: &str, b: &str) -> bool {
    let written = match HOST {
        PathRules::Posix => a == b,
        PathRules::Windows => same_path_key(a, HOST) == same_path_key(b, HOST),
    };
    written || matches!((resolved_key(a), resolved_key(b)), (Ok(a), Ok(b)) if a == b)
}

fn parent(p: &str) -> String {
    Path::new(p)
        .parent()
        .map_or_else(String::new, |p| p.to_string_lossy().into_owned())
}

/// Whether something is at `p`. An error is "cannot tell".
fn is_there(p: &str) -> io::Result<bool> {
    match fs::metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether the git folder at `p` is a worktree's record: only those name a worktree.
fn is_record(p: &str) -> io::Result<bool> {
    is_there(&format!("{p}/gitdir"))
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

/// Whether `path`, written in a file in `folder`, leads to `target` from there.
fn leads_to(folder: &str, path: &str, target: &str) -> bool {
    let folder = real_path(folder).unwrap_or_else(|_| folder.to_owned());
    same(&resolve(&folder, path, HOST), target)
}

/// Makes `file` name `target`, unless `line`, what is there, leads there already.
fn point(file: &str, line: Line, prefix: &str, target: &str, mark: &str) -> io::Result<()> {
    if leads_to(&parent(file), &line.path, target) {
        return Ok(());
    }
    // Git writes forward slashes on Windows too.
    let target = if cfg!(windows) {
        target.replace('\\', "/")
    } else {
        target.to_owned()
    };
    let text = format!("{prefix}{target}\n");
    replace_file(Path::new(file), line.permissions, text.as_bytes(), mark)
}

/// How a `.git` file fares after a move.
enum Tree {
    /// It and its record name each other.
    Tied,
    /// Nothing to do.
    Works,
    Broken,
}

/// A folder that has moved.
struct Moved<'a> {
    /// The old folder with links resolved, as git writes it, and as it was written.
    from: [String; 2],
    to: &'a str,
    /// The change's id.
    mark: &'a str,
}

impl Moved<'_> {
    /// Where `p` is now.
    fn follow(&self, p: &str) -> String {
        self.from
            .iter()
            .find_map(|from| replant(p, from, self.to))
            .unwrap_or_else(|| p.to_owned())
    }

    /// Where `p`, a place of now, was: what a relative path in a file there started from.
    fn before(&self, p: &str) -> String {
        let [real, _] = &self.from;
        replant(p, self.to, real).unwrap_or_else(|| p.to_owned())
    }

    /// The `.git` file the record at `record` names, where it is now, and the line that says so.
    fn tree_of(&self, record: &str) -> io::Result<(String, Line)> {
        let named = read_line(&Path::new(record).join("gitdir"), "")?;
        let tree = self.follow(&resolve(&self.before(record), &named.path, HOST));
        Ok((tree, named))
    }

    /// Whether the record at `record` and the `.git` file `tree` it names, both places of now, name
    /// each other again.
    fn tie(&self, record: &str, tree: &str, named: Line) -> io::Result<bool> {
        let link = read_line(Path::new(tree), GITDIR)?;
        let target = resolve(&parent(&self.before(tree)), &link.path, HOST);
        if !same(&self.follow(&target), record) {
            return Ok(false);
        }
        point(tree, link, GITDIR, record, self.mark)?;
        point(&format!("{record}/gitdir"), named, "", tree, self.mark)?;
        Ok(true)
    }

    /// A repository's record of a worktree.
    fn record(&self, record: &str, repair: &mut Repair) {
        let left = match self.tree_of(record) {
            Ok((tree, named)) if Path::new(&tree).file_name() == Some(OsStr::new(".git")) => {
                if matches!(self.tie(record, &tree, named), Ok(true)) {
                    repair.repaired += 1;
                    return;
                }
                parent(&tree)
            }
            _ => record.to_owned(),
        };
        repair.left.push(left);
    }

    /// The `.git` file of a worktree or a submodule. One that led nowhere before is not the move's doing.
    fn tree(&self, file: &str) -> io::Result<Tree> {
        let link = read_line(Path::new(file), GITDIR)?;
        let was = resolve(&parent(&self.before(file)), &link.path, HOST);
        let target = self.follow(&was);
        let works = |yes| if yes { Tree::Works } else { Tree::Broken };
        if !is_there(&target)? {
            // What is elsewhere may only be away: a drive that is not connected.
            return Ok(works(target != was));
        }
        if !is_record(&target)? {
            return Ok(works(leads_to(&parent(file), &link.path, &target)));
        }
        let (tree, named) = self.tree_of(&target)?;
        let tied = same(&tree, file) && self.tie(&target, file, named)?;
        Ok(if tied { Tree::Tied } else { Tree::Broken })
    }

    /// Everything git keeps under `dir`. Links are not followed; a folder that cannot be listed is
    /// passed over.
    fn visit(&self, dir: &Path, repair: &mut Repair) {
        let mut folders = Vec::new();
        let (mut head, mut objects) = (false, false);
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (Ok(kind), name) = (entry.file_type(), entry.file_name()) else {
                continue;
            };
            if kind.is_dir() {
                objects |= name == "objects";
                folders.push(entry);
            } else if kind.is_file() && name == ".git" {
                let path = entry.path();
                match path.to_str().map(|file| self.tree(file)) {
                    Some(Ok(Tree::Tied)) => repair.repaired += 1,
                    Some(Ok(Tree::Works)) => {}
                    _ => repair.left.push(dir.to_string_lossy().into_owned()),
                }
            }
            head |= name == "HEAD";
        }
        // A repository, bare ones and those of submodules (`.git/modules`) included.
        let repository = head && objects;
        for folder in folders {
            let (path, name) = (folder.path(), folder.file_name());
            if !repository || name == "modules" {
                self.visit(&path, repair);
            } else if name == "worktrees" {
                for record in fs::read_dir(path).into_iter().flatten().flatten() {
                    if record.file_type().is_ok_and(|kind| kind.is_dir()) {
                        match record.path().to_str() {
                            Some(record) => self.record(record, repair),
                            None => repair
                                .left
                                .push(record.path().to_string_lossy().into_owned()),
                        }
                    }
                }
            }
        }
    }
}

/// `from` is now at `to`: ties every linked worktree in it, and every one of a repository in it, to
/// where the two are now. `mark` is the change's id.
pub(crate) fn repair(from: &str, to: &str, mark: &str) -> Repair {
    let moved = Moved {
        from: [
            real_path(from).unwrap_or_else(|_| from.to_owned()),
            from.to_owned(),
        ],
        to,
        mark,
    };
    let mut repair = Repair::default();
    moved.visit(Path::new(to), &mut repair);
    repair.left.sort();
    repair.left.dedup();
    repair
}

/// Whether a copy of `root` would share a repository with the original through the `.git` file or link
/// at `rel` (forward slashes): it leads out of the folder, is a full path, or belongs to a worktree of a
/// repository in the folder. What leads nowhere in the folder shares nothing.
pub(crate) fn is_shared_by_a_copy(root: &str, rel: &str) -> io::Result<bool> {
    let root = real_path(root)?;
    let file = format!("{root}/{rel}");
    let path = if fs::symlink_metadata(&file)?.is_symlink() {
        fs::read_link(&file)?
            .into_os_string()
            .into_string()
            .map_err(|_| io::ErrorKind::InvalidData)?
    } else {
        match read_line(Path::new(&file), GITDIR) {
            // Git cannot use it either.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(false),
            line => line?.path,
        }
    };
    let target = resolve(&parent(&file), &path, HOST);
    if replant(&target, &root, "").is_none() {
        return Ok(true);
    }
    Ok(is_there(&target)? && (is_absolute(&path, HOST) || is_record(&target)?))
}

/// Whether the settings file of a repository at `rel` in `root` names a work folder (`core.worktree`) by
/// a full path or outside `root`: a copy's git would work there, not in the copy.
pub(crate) fn works_elsewhere(root: &str, rel: &str) -> io::Result<bool> {
    let root = real_path(root)?;
    let file = format!("{root}/{rel}");
    let text = match read_text(Path::new(&file), MAX_CONFIG) {
        // A link to nothing.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        text => text?,
    };
    Ok(parse_git_config(&text).iter().any(|e| {
        e.section.eq_ignore_ascii_case("core")
            && e.sub.is_none()
            && e.name == "worktree"
            && e.value.as_deref().is_some_and(|path| {
                is_absolute(path, HOST)
                    || replant(&resolve(&parent(&file), path, HOST), &root, "").is_none()
            })
    }))
}

/// Whether `folder` is a submodule: its `.git` file leads, by a relative path, to a git folder outside
/// that is no worktree's record. The parent repository knows it by its place, so it cannot be moved
/// alone.
pub(crate) fn is_submodule(folder: &str) -> io::Result<bool> {
    let root = real_path(folder)?;
    let link = match read_line(&Path::new(folder).join(".git"), GITDIR) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(false),
        link => link?,
    };
    if is_absolute(&link.path, HOST) {
        return Ok(false);
    }
    let target = resolve(&root, &link.path, HOST);
    Ok(replant(&target, &root, "").is_none() && is_there(&target)? && !is_record(&target)?)
}
