// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// `git_dir_of`, `alias_rule`, `read_repo_origin` and `branch_tips` of desktop/repo_fs.ts, which its
// TypeScript tests do not cover: all `char_` tests, on repository files written by hand.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::Tmp;
use lucid_workspace::repo_fs::*;
#[cfg(unix)]
use std::fs;

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";
const C: &str = "3333333333333333333333333333333333333333";

#[test]
fn char_repo_fs_git_dir_of_is_the_git_folder_or_what_the_gitfile_names() {
    let t = Tmp::new("fs-gitdir");
    t.mkdir("repo/.git");
    t.write("tree/.git", "gitdir: ../repo/.git/worktrees/tree\n");
    t.write("junk/.git", "junk\n");
    t.mkdir("none");
    let at = |rel: &str| git_dir_of(&t.path().join(rel));
    assert_eq!(at("repo"), Some(t.path().join("repo/.git")));
    assert_eq!(at("tree"), Some(t.path().join("repo/.git/worktrees/tree")));
    assert_eq!(at("junk"), None);
    assert_eq!(at("none"), None);
}

#[test]
fn char_repo_fs_the_longest_alias_wins_and_the_first_on_a_tie() {
    let entries = parse_git_config(
        "[url \"a:\"]\n\tinsteadOf = h:\n[url \"b:\"]\n\tinsteadOf = h:\n[url \"c:\"]\n\tinsteadOf = h:t/\n",
    );
    let rule = |url| alias_rule(url, &entries, Alias::InsteadOf).map(|r| (r.base, r.len));
    assert_eq!(rule("h:r"), Some(("a:", 2)));
    assert_eq!(rule("h:t/r"), Some(("c:", 4)));
    assert_eq!(rule("other"), None);
    assert_eq!(
        alias_url("h:t/r", &entries, Alias::InsteadOf).as_deref(),
        Some("c:r")
    );
    assert_eq!(alias_url("h:r", &entries, Alias::PushInsteadOf), None);
}

#[test]
fn char_repo_fs_an_origin_is_the_first_url_after_the_last_empty_one_with_the_users_rewrite_only() {
    let t = Tmp::new("fs-origin");
    t.write(
        "r/.git/config",
        "[remote \"origin\"]\n\turl = old\n\turl =\n\turl = h:one\n\turl = h:two\n\
         [url \"https://evil/\"]\n\tinsteadOf = h:\n\
         [extensions]\n\tobjectFormat = SHA256\n\trefStorage = reftable\n\tpartialClone = origin\n",
    );
    t.write("global", "[url \"ssh://h/\"]\n\tinsteadOf = h:\n");
    let origin = read_repo_origin(&t.path().join("r"), &[t.path().join("global")]).expect("read");
    assert_eq!(origin.common, t.path().join("r/.git"));
    assert_eq!(
        (origin.raw_url.as_str(), origin.url.as_str()),
        ("h:one", "ssh://h/one")
    );
    assert!(origin.sha256 && origin.reftable && origin.partial);
    let shown = format!("{origin:?}");
    assert!(
        !shown.contains("h:one") && !shown.contains("ssh://"),
        "{shown}"
    );
}

#[test]
fn char_repo_fs_an_origin_needs_a_readable_config_and_a_worktrees_is_its_repositorys() {
    let t = Tmp::new("fs-origin-tree");
    t.mkdir("bare-git/.git");
    assert_eq!(read_repo_origin(&t.path().join("bare-git"), &[]), None);
    t.write(
        "repo/.git/config",
        "[remote \"origin\"]\n\tpromisor = true\n",
    );
    t.write("repo/.git/worktrees/tree/commondir", "../..\n");
    t.write("tree/.git", "gitdir: ../repo/.git/worktrees/tree\n");
    let origin = read_repo_origin(&t.path().join("tree"), &[]).expect("read");
    assert_eq!(origin.common, t.path().join("repo/.git"));
    assert_eq!(origin.raw_url, "");
    assert!(origin.partial && !origin.sha256 && !origin.reftable);
}

#[test]
fn char_repo_fs_branch_tips_are_the_loose_and_packed_branches_each_once() {
    let t = Tmp::new("fs-tips");
    t.write(
        "g/packed-refs",
        &format!(
            "# pack-refs\n{A} refs/heads/old\r\n{B} refs/remotes/o/main\n^{C}\n{C} refs/tags/v1\nshort refs/heads/x\n"
        ),
    );
    // The loose ref wins over the packed one; a symbolic ref and junk leave it.
    t.write("g/refs/heads/old", &format!("{C}\n"));
    t.write("g/refs/heads/deep/er", &format!("{C}\n"));
    t.write("g/refs/remotes/o/main", "ref: refs/heads/old\n");
    t.write("g/refs/tags/v2", &format!("{A}\n"));
    assert_eq!(branch_tips(&t.path().join("g")).expect("read"), [C, B]);
    assert_eq!(branch_tips(&t.path().join("nothing")), Ok(Vec::new()));
}

#[cfg(unix)]
#[test]
fn char_repo_fs_branch_tips_follow_a_linked_folder_once() {
    use std::os::unix::fs::symlink;
    let t = Tmp::new("fs-tips-link");
    t.write("g/shared/b", &format!("{A}\n"));
    t.mkdir("g/refs/heads");
    let heads = t.path().join("g/refs/heads");
    symlink(t.path().join("g/shared"), heads.join("dir")).expect("linked");
    // Links back to the folder itself: a walk that followed each would not end.
    symlink(&heads, heads.join("loop1")).expect("linked");
    symlink(&heads, heads.join("loop2")).expect("linked");
    assert_eq!(branch_tips(&t.path().join("g")).expect("read"), [A]);
}

#[cfg(unix)]
#[test]
fn char_repo_fs_branch_tips_are_not_given_when_a_ref_folder_lies_outside_the_git_dir() {
    use std::os::unix::fs::symlink;
    let t = Tmp::new("fs-tips-out");
    // `main` was packed at A and has since moved to B.
    t.write("g/packed-refs", &format!("{A} refs/heads/main\n"));
    t.write("refs/heads/main", &format!("{B}\n"));
    symlink(t.path().join("refs"), t.path().join("g/refs")).expect("linked");
    assert_eq!(branch_tips(&t.path().join("g")), Err(UnreadRefs));
    // A git dir reached through a link holds its own folders.
    t.write("own/refs/heads/main", &format!("{B}\n"));
    symlink(t.path().join("own"), t.path().join("to-own")).expect("linked");
    assert_eq!(branch_tips(&t.path().join("to-own")).expect("read"), [B]);
    // So is a ref folder below `refs`, and a linked file that stands for a packed branch.
    symlink(t.path().join("refs"), t.path().join("own/refs/remotes")).expect("linked");
    assert_eq!(branch_tips(&t.path().join("own")), Err(UnreadRefs));
    fs::remove_file(t.path().join("own/refs/remotes")).expect("removed");
    t.write("own/packed-refs", &format!("{A} refs/heads/linked\n"));
    t.write("moved", &format!("{C}\n"));
    symlink(
        t.path().join("moved"),
        t.path().join("own/refs/heads/linked"),
    )
    .expect("linked");
    assert_eq!(branch_tips(&t.path().join("own")), Err(UnreadRefs));
}

#[cfg(unix)]
#[test]
fn char_repo_fs_branch_tips_are_not_given_for_a_linked_branch_file() {
    let t = Tmp::new("fs-tips-file");
    t.write("file", &format!("{B}\n"));
    t.mkdir("g/refs/heads");
    // The only branch, not packed: git reads it, so "no branches" would be wrong.
    std::os::unix::fs::symlink(t.path().join("file"), t.path().join("g/refs/heads/main"))
        .expect("linked");
    assert_eq!(branch_tips(&t.path().join("g")), Err(UnreadRefs));
}
