// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A lane's own git worktree of the folder the user picked (port of `desktop/lane_worktree.ts`):
//! the lane gets its own files and its own branch (`lucid/<name>-<id>`, or `remote/<lane id>` for a
//! remote controller lane) in `<repo>.lucid-worktrees/`, beside the repository. Nothing here merges,
//! rebases or deletes a branch that holds work. The worktree starts at the checkout's HEAD commit, so
//! uncommitted edits in the original folder are not in it.
//!
//! An agent can write the repository, so every git call goes through [`HostGit`]. A submodule
//! carries its own config, which `HostGit` does not check, so status never enters one
//! (`--ignore-submodules=dirty`) and a worktree holding a populated one is not staged.
//!
//! The calls block; run them off the UI thread.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

use lucid_workspace::agent_folder::plain;
use lucid_workspace::git_broker::{EngineWorktree, worktree_record};
use lucid_workspace::host_git::{HOST_GIT_TIMEOUT, HostGit, HostGitOptions, HostGitResult};
use lucid_workspace::repo_fs::key_of;
use serde::{Deserialize, Serialize};

/// The identity of the snapshot commit a closing lane leaves. The engine made it, so it carries the
/// engine's name, and no signing prompt can stall it.
const SNAPSHOT_IDENTITY: [&str; 6] = [
    "-c",
    "user.name=LUCID remote lane",
    "-c",
    "user.email=remote-lane@lucid.invalid",
    "-c",
    "commit.gpgsign=false",
];

/// Where a worktree goes and what it is called.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct WorktreePlan {
    /// Where the worktree is created: `<repo>.lucid-worktrees/<slug>`, beside the repository.
    pub path: String,
    /// The new branch the lane works on.
    pub branch: String,
    /// The lane's folder: the same subfolder of the worktree that the user picked in the repository.
    pub lane_cwd: String,
}

/// A worktree that was made, as it is kept to close or undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct LaneWorktree {
    /// The top folder of the repository it was made from.
    pub root: String,
    /// The worktree's folder.
    pub path: String,
    /// The branch the lane works on.
    pub branch: String,
}

/// What making a worktree gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct CreatedWorktree {
    /// The worktree.
    #[serde(flatten)]
    pub worktree: LaneWorktree,
    /// The folder the lane starts in.
    pub lane_cwd: String,
}

/// Why no worktree was made, in words the spawn form shows as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct WorktreeRefusal {
    /// The words.
    pub reason: String,
    /// `no-repo` when the folder is not in a repository with a commit, so no worktree is possible
    /// there at all, as opposed to git failing on a repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
}

/// Where the worktree of a lane called `name` goes. `root` is the repository's top folder, `cwd` the
/// folder the user picked (the root or a folder in it), `suffix` the uniqueness tag. The slug keeps
/// only `[a-z0-9-]`, so it is a branch name and a folder name on every platform.
#[must_use]
pub fn worktree_plan(root: &str, cwd: &str, name: &str, suffix: &str) -> WorktreePlan {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|w| !w.is_empty())
        .collect();
    let mut base = words.join("-");
    base.truncate(32); // ASCII only
    if base.is_empty() {
        base.push_str("lane");
    }
    let slug = format!("{base}-{suffix}");
    let branch = format!("lucid/{slug}");
    placed(root, cwd, &slug, branch)
}

/// The review worktree of a remote controller lane: placed as by [`worktree_plan`], on the branch
/// `remote/<lane id>`, so the owner finds every remote lane's work by its lane id.
#[must_use]
pub fn remote_worktree_plan(root: &str, cwd: &str, lane_id: &str) -> WorktreePlan {
    placed(
        root,
        cwd,
        &format!("remote-{lane_id}"),
        format!("remote/{lane_id}"),
    )
}

/// `path.resolve` without a look at the disk.
fn normal(p: &str) -> PathBuf {
    let mut out = PathBuf::new();
    // `absolute` refuses only an empty path.
    let full = std::path::absolute(p)
        .or_else(|_| std::env::current_dir())
        .unwrap_or_else(|_| p.into());
    for part in full.components() {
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

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn placed(root: &str, cwd: &str, slug: &str, branch: String) -> WorktreePlan {
    let root = normal(root);
    let mut path = root.parent().unwrap_or(&root).to_path_buf();
    let name = root.file_name().map(|n| n.to_string_lossy());
    path.push(format!(
        "{}.lucid-worktrees",
        name.as_deref().unwrap_or_default()
    ));
    path.push(slug);
    let cwd = normal(cwd);
    let mut rest = cwd.components();
    let below = root.components().all(|part| {
        rest.next()
            .is_some_and(|other| key_of(&text(part.as_ref())) == key_of(&text(other.as_ref())))
    });
    let sub = rest.as_path();
    // A first name that begins with ".." counts as outside, as in the TS test of the relative path.
    let inside = below && !sub.as_os_str().is_empty() && !text(sub).starts_with("..");
    let lane_cwd = if inside { path.join(sub) } else { path.clone() };
    WorktreePlan {
        lane_cwd: text(&lane_cwd),
        path: text(&path),
        branch,
    }
}

/// One host git call, its output trimmed as JavaScript trims it.
fn run(git: &HostGit, dir: &str, args: &[&str], o: &HostGitOptions<'_>) -> HostGitResult {
    let mut r = git.run(Path::new(dir), args, o);
    r.out = r
        .out
        .trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
        .to_owned();
    r
}

fn plain_run(git: &HostGit, dir: &str, args: &[&str]) -> HostGitResult {
    run(git, dir, args, &HostGitOptions::default())
}

/// The last line of git's complaint.
fn last_line(err: &str) -> &str {
    err.rsplit('\n')
        .next()
        .filter(|l| !l.is_empty())
        .unwrap_or("unknown error")
}

/// Makes the lane's worktree on a new branch from the checkout's HEAD.
///
/// # Errors
///
/// Why there is no worktree, in words the spawn form shows as they are.
pub fn create_lane_worktree(
    git: &HostGit,
    cwd: &str,
    name: &str,
) -> Result<CreatedWorktree, WorktreeRefusal> {
    let Some(root) = repo_root(git, cwd) else {
        return Err(WorktreeRefusal {
            reason: format!(
                "\"{cwd}\" is not inside a git repository, so it cannot have its own worktree. Spawn it without the worktree option, or pick a folder inside a repo."
            ),
            code: Some("no-repo"),
        });
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    let plan = worktree_plan(&root, cwd, name, &id[..6]);
    add_worktree(git, root, plan)
}

/// The review worktree of a remote controller lane, on `remote/<lane id>`. `None` when `workspace`
/// is in no git repository (the lane then runs in the workspace itself).
#[must_use]
pub fn create_remote_lane_worktree(
    git: &HostGit,
    workspace: &str,
    lane_id: &str,
) -> Option<Result<CreatedWorktree, WorktreeRefusal>> {
    let root = repo_root(git, workspace)?;
    let plan = remote_worktree_plan(&root, workspace, lane_id);
    Some(add_worktree(git, root, plan))
}

/// The top folder of the repository holding `cwd`. Only paths are read here; the config check comes
/// with the first call that works on the repository.
fn repo_root(git: &HostGit, cwd: &str) -> Option<String> {
    let found = git.repo_paths(Path::new(cwd), HOST_GIT_TIMEOUT).ok()?;
    Some(text(&found.top))
}

fn add_worktree(
    git: &HostGit,
    root: String,
    plan: WorktreePlan,
) -> Result<CreatedWorktree, WorktreeRefusal> {
    let head = plain_run(git, &root, &["rev-parse", "--verify", "--quiet", "HEAD"]);
    if let Some(reason) = head.refused {
        return Err(WorktreeRefusal { reason, code: None });
    }
    if !head.ok {
        return Err(WorktreeRefusal {
            reason: format!(
                "the repository at \"{root}\" has no commits yet, so there is nothing to start a worktree from. Commit once, then spawn again."
            ),
            code: Some("no-repo"),
        });
    }
    let lazy = HostGitOptions {
        lazy_fetch: true,
        ..HostGitOptions::default()
    };
    let args = ["worktree", "add", "-b", &plan.branch, &plan.path, "HEAD"];
    let add = run(git, &root, &args, &lazy);
    if !add.ok {
        return Err(WorktreeRefusal {
            reason: format!("git could not create the worktree: {}", last_line(&add.err)),
            code: None,
        });
    }
    Ok(CreatedWorktree {
        worktree: LaneWorktree {
            root,
            path: plan.path,
            branch: plan.branch,
        },
        lane_cwd: plan.lane_cwd,
    })
}

/// The engine's record of a lane worktree it made, in real paths, for the git broker to accept that
/// worktree's gitfile. Taken right after the worktree is made, or from a record only the engine
/// writes; `None` when either folder is gone.
#[must_use]
pub fn lane_worktree_record(root: &str, path: &str) -> Option<EngineWorktree> {
    let real = |p: &str| {
        fs::canonicalize(p)
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    };
    Some(worktree_record(&plain(real(root)?), &plain(real(path)?)))
}

/// A submodule or nested repository `git add -A` would look inside, relative to `dir`. A submodule
/// counts only when its folder holds a repository.
fn nested_repository(git: &HostGit, dir: &str) -> Result<Option<String>, String> {
    let staged = plain_run(git, dir, &["ls-files", "--stage", "-z"]);
    if !staged.ok {
        return Err(staged.err);
    }
    let link = staged
        .out
        .split('\0')
        .filter(|e| e.starts_with("160000 "))
        .map(|e| e.split_once('\t').map_or(e, |(_, p)| p))
        .find(|p| Path::new(dir).join(p).join(".git").exists());
    if let Some(link) = link {
        return Ok(Some(link.to_owned()));
    }
    // An untracked nested repository is listed as its folder, with a trailing slash.
    let others = plain_run(
        git,
        dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    );
    if !others.ok {
        return Err(others.err);
    }
    Ok(others
        .out
        .split('\0')
        .find(|p| p.ends_with('/'))
        .map(str::to_owned))
}

/// Commits the uncommitted work of the worktree (tracked changes and new files; ignored files are
/// not work) onto its branch: the commit, or `None` when there was none.
fn snapshot(git: &HostGit, wt: &LaneWorktree, message: &str) -> Result<Option<String>, String> {
    let path = wt.path.as_str();
    // `--untracked-files=normal` whatever the user set: with status.showUntrackedFiles=no a new file
    // would be missing here and deleted by the removal.
    let status = plain_run(
        git,
        path,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
        ],
    );
    if !status.ok {
        return Err(format!(
            "git could not read the worktree: {}",
            last_line(&status.err)
        ));
    }
    if status.out.is_empty() {
        return Ok(None);
    }
    match nested_repository(git, path) {
        Err(err) => {
            return Err(format!(
                "git could not list the worktree's files, so its worktree stays at {path}: {}",
                last_line(&err)
            ));
        }
        Ok(Some(nested)) => {
            return Err(format!(
                "the worktree holds another git repository at {nested}. Staging it would run that repository's own git settings on this computer, outside the sandbox, so LUCID did not snapshot the agent's work and its worktree stays at {path}. Commit or move that work from a terminal, then close the lane again."
            ));
        }
        Ok(None) => {}
    }
    let mut made = plain_run(git, path, &["add", "-A"]);
    if made.ok {
        let mut commit = SNAPSHOT_IDENTITY.to_vec();
        commit.extend(["commit", "--no-verify", "-q", "-m", message]);
        made = plain_run(git, path, &commit);
    }
    if !made.ok {
        return Err(format!(
            "git could not commit the agent's work to {}, so its worktree stays at {path}: {}",
            wt.branch,
            last_line(&made.err)
        ));
    }
    let head = plain_run(git, path, &["rev-parse", "HEAD"]).out;
    Ok((!head.is_empty()).then_some(head))
}

/// Why the folder at `wt.path` is no longer the lane's worktree on its branch. Only that worktree is
/// removed: a folder that was replaced is somebody else's files, and one whose HEAD left the branch
/// may hold commits nothing else reaches. git is asked inside the folder, so a replacement cannot
/// pass on the repository's records.
fn not_the_worktree(git: &HostGit, wt: &LaneWorktree) -> Option<String> {
    let path = wt.path.as_str();
    let dirs = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let mut asked = dirs.to_vec();
    asked.insert(2, "--show-toplevel");
    let inside = plain_run(git, path, &asked);
    if !inside.ok {
        let why = last_line(&inside.err);
        return Some(format!("git could not read the worktree: {why}"));
    }
    let root = plain_run(git, &wt.root, &dirs);
    if !root.ok {
        let why = last_line(&root.err);
        return Some(format!("git could not read {}: {why}", wt.root));
    }
    let mut lines = inside.out.lines();
    let top = lines.next().unwrap_or_default();
    let common = lines.next().unwrap_or_default();
    let same = |a: &str, b: &str| {
        fs::canonicalize(a).is_ok_and(|a| fs::canonicalize(b).is_ok_and(|b| a == b))
    };
    if !same(top, path) || !same(common, &root.out) {
        return Some(format!(
            "the folder at {path} is no longer the worktree of {}, so LUCID left it as it is.",
            wt.root
        ));
    }
    let head = plain_run(git, path, &["symbolic-ref", "-q", "HEAD"]).out;
    let branch = wt.branch.as_str();
    if head.strip_prefix("refs/heads/") == Some(branch) {
        return None;
    }
    let on = if head.is_empty() {
        "on no branch (detached HEAD)".to_owned()
    } else {
        format!("on {}", head.replacen("refs/heads/", "", 1))
    };
    Some(format!(
        "the worktree is {on}, not on {branch}, so it stays at {path}. Switch it back or keep that work from a terminal, then close the lane again."
    ))
}

/// Ends a lane's worktree and keeps its branch. Uncommitted work is first committed onto the branch
/// as one snapshot commit, so removing the folder loses nothing; only then is the worktree removed.
/// Gives the snapshot's id, or `None` when the worktree was clean or already gone.
///
/// # Errors
///
/// Why the worktree stays where it is: git refused the snapshot, and the folder is the only copy of
/// that work.
pub fn close_lane_worktree(
    git: &HostGit,
    wt: &LaneWorktree,
    message: &str,
) -> Result<Option<String>, String> {
    let mut commit = None;
    if Path::new(&wt.path).exists() {
        if let Some(why) = not_the_worktree(git, wt) {
            return Err(why);
        }
        commit = snapshot(git, wt, message)?;
        plain_run(git, &wt.root, &["worktree", "remove", "--force", &wt.path]);
        discard(Path::new(&wt.path));
    }
    plain_run(git, &wt.root, &["worktree", "prune"]);
    Ok(commit)
}

/// Undoes a worktree whose lane never started. Only ever called on a worktree made in the same
/// request, which has no work in it yet; best effort.
pub fn remove_lane_worktree(git: &HostGit, wt: &LaneWorktree) {
    plain_run(git, &wt.root, &["worktree", "remove", "--force", &wt.path]);
    let writes_config = HostGitOptions {
        writes_config: true,
        ..HostGitOptions::default()
    };
    run(git, &wt.root, &["branch", "-D", &wt.branch], &writes_config);
    discard(Path::new(&wt.path));
}

/// Deletes what is left of a worktree's folder, then its `.lucid-worktrees` parent if this was the
/// last one. On Windows a child that is still ending can hold the folder as its own, so git drops the
/// files and leaves the empty folder: the delete is tried again past that.
fn discard(path: &Path) {
    for attempt in 1..=10 {
        let gone = if path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            fs::remove_file(path)
        } else {
            fs::remove_dir_all(path)
        };
        let busy = gone.is_err_and(|e| {
            matches!(
                e.kind(),
                io::ErrorKind::ResourceBusy | io::ErrorKind::DirectoryNotEmpty
            ) || (cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied)
        });
        if !busy {
            break;
        }
        thread::sleep(Duration::from_millis(200 * attempt));
    }
    // Refuses a folder that is not empty: other worktrees live there.
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir(parent);
    }
}
