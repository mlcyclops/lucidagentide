// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/repo_fs.test.ts plus characterization tests. Every repo is built by writing the
// files git would have written; the global config is always injected.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::ffi::OsString;
use std::path::PathBuf;

use common::Tmp;
use lucid_workspace::repo_fs::*;
use lucid_workspace::repo_identity::{RepoView, push_from};

const SHA_MAIN: &str = "3f786850e387550fdab836ed7e6dc881de23001b";
const SHA_DEV: &str = "89e6c98d92887913cadf06b2adb97f26cde4849b";
const SHA_TAG: &str = "2e65efe2a145dda7ee51d1741299f848e5bf752e";
const SHA_PEEL: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
const ORIGIN: &str = "[remote \"origin\"]\n\turl = https://github.com/acme/widgets.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n";

/// Write `files` under `tmp/name` and return the folder.
fn repo(tmp: &Tmp, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = tmp.path().join(name);
    std::fs::create_dir_all(&root).expect("mkdir");
    for (rel, text) in files {
        tmp.write(&format!("{name}/{rel}"), text);
    }
    root
}

fn view(root: &std::path::Path) -> Option<RepoView> {
    read_repo_view(root, &[])
}

fn short(sha: &str) -> String {
    sha[..7].to_owned()
}

fn text(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

#[test]
fn ts_repo_fs_a_nested_folder_resolves_to_the_outer_repo_root() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "nested",
        &[(".git/HEAD", "ref: refs/heads/main\n"), ("a/b/c.txt", "x")],
    );
    assert_eq!(find_repo_root(&root.join("a/b")), Some(root.clone()));
    assert_eq!(find_repo_root(&root), Some(root));
}

#[test]
fn ts_repo_fs_a_worktrees_git_file_marks_a_root_too() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "gitfile-root",
        &[(".git", "gitdir: /nowhere\n"), ("src/x.ts", "")],
    );
    assert_eq!(find_repo_root(&root.join("src")), Some(root));
}

#[test]
fn ts_repo_fs_a_folder_inside_git_is_in_no_work_tree() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "inside-git",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/objects/info/x", ""),
        ],
    );
    assert_eq!(find_repo_root(&root.join(".git/objects")), None);
}

#[test]
fn ts_repo_fs_a_folder_in_no_repo_is_null_and_has_no_view() {
    let t = Tmp::new("fs");
    let plain = repo(&t, "plain", &[("sub/readme.txt", "x")]);
    assert_eq!(find_repo_root(&plain.join("sub")), None);
    assert_eq!(view(&plain), None);
}

#[test]
fn char_repo_fs_an_empty_folder_name_is_the_current_folder() {
    let here = std::env::current_dir().expect("cwd");
    assert!(find_repo_root(&here).is_some(), "the crate sits in a repo");
    assert_eq!(
        find_repo_root(std::path::Path::new("")),
        find_repo_root(&here)
    );
}

#[test]
fn ts_repo_fs_normal_repo_with_a_loose_ref() {
    let t = Tmp::new("fs");
    let config = format!(
        "[core]\n\tbare = false\n{ORIGIN}[branch \"main\"]\n\tremote = origin\n\tmerge = refs/heads/main\n"
    );
    let root = repo(
        &t,
        "normal",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/refs/heads/main", &format!("{SHA_MAIN}\n")),
            (".git/config", &config),
        ],
    );
    assert_eq!(
        view(&root),
        Some(RepoView {
            root: text(&root),
            name: "normal".into(),
            branch: "main".into(),
            head: short(SHA_MAIN),
            worktree: false,
            remotes: 1,
            push: Some(push_from(
                "origin",
                "main",
                "https://github.com/acme/widgets.git"
            )),
        })
    );
}

#[test]
fn ts_repo_fs_packed_refs_only_comment_and_peeled_lines_are_skipped() {
    let t = Tmp::new("fs");
    let packed = format!(
        "# pack-refs with: peeled fully-peeled sorted \n{SHA_TAG} refs/tags/v1\n^{SHA_PEEL}\n{SHA_DEV} refs/heads/dev\n{SHA_MAIN} refs/heads/main\n"
    );
    let root = repo(
        &t,
        "packed",
        &[
            (".git/HEAD", "ref: refs/heads/dev\n"),
            (".git/packed-refs", &packed),
            (".git/refs/heads/.keep", ""),
        ],
    );
    let v = view(&root).expect("view");
    assert_eq!((v.branch.as_str(), v.head), ("dev", short(SHA_DEV)));
    assert_eq!((v.remotes, v.push), (0, None));
}

#[test]
fn ts_repo_fs_a_loose_ref_wins_over_a_stale_packed_one() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "loose-wins",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/refs/heads/main", &format!("{SHA_DEV}\n")),
            (".git/packed-refs", &format!("{SHA_MAIN} refs/heads/main\n")),
        ],
    );
    assert_eq!(view(&root).expect("view").head, short(SHA_DEV));
}

#[test]
fn ts_repo_fs_detached_head_no_branch_short_sha_push_still_names_the_remote() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "detached",
        &[
            (".git/HEAD", &format!("{SHA_MAIN}\n")),
            (".git/config", ORIGIN),
        ],
    );
    let v = view(&root).expect("view");
    assert_eq!((v.branch.as_str(), v.head), ("", short(SHA_MAIN)));
    assert_eq!(
        v.push,
        Some(push_from(
            "origin",
            "",
            "https://github.com/acme/widgets.git"
        ))
    );
}

#[test]
fn ts_repo_fs_unborn_branch_branch_named_no_head() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "unborn",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/refs/heads/.keep", ""),
        ],
    );
    let v = view(&root).expect("view");
    assert_eq!((v.branch.as_str(), v.head.as_str()), ("main", ""));
    assert_eq!(v.push, None);
}

#[test]
fn ts_repo_fs_reftable_branch_and_head_unknown_config_still_read() {
    let t = Tmp::new("fs");
    let config = format!("[extensions]\n\trefStorage = reftable\n{ORIGIN}");
    let root = repo(
        &t,
        "reftable",
        &[
            (".git/HEAD", "ref: refs/heads/.invalid\n"),
            (
                ".git/reftable/tables.list",
                "0x000000000001-0x000000000002-abcd.ref\n",
            ),
            (".git/config", &config),
        ],
    );
    let v = view(&root).expect("view");
    assert_eq!((v.branch.as_str(), v.head.as_str(), v.remotes), ("", "", 1));
    assert_eq!(
        v.push,
        Some(push_from(
            "origin",
            "",
            "https://github.com/acme/widgets.git"
        ))
    );
}

#[test]
fn ts_repo_fs_a_gitdir_with_no_head_is_not_a_repo() {
    let t = Tmp::new("fs");
    let root = repo(&t, "no-head", &[(".git/config", ORIGIN)]);
    assert_eq!(view(&root), None);
}

#[test]
fn ts_repo_fs_linked_worktree_absolute_gitdir_commondir_refs_and_config_from_the_common_dir() {
    let t = Tmp::new("fs");
    let config = format!(
        "[extensions]\n\tworktreeConfig = true\n{ORIGIN}[remote \"fork\"]\n\turl = git@github.com:me/widgets.git\n"
    );
    let main = repo(
        &t,
        "wt-main",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/refs/heads/main", &format!("{SHA_MAIN}\n")),
            (".git/refs/heads/feature", &format!("{SHA_DEV}\n")),
            (".git/config", &config),
            (
                ".git/worktrees/wt-feature/HEAD",
                "ref: refs/heads/feature\n",
            ),
            (".git/worktrees/wt-feature/commondir", "../..\n"),
            (
                ".git/worktrees/wt-feature/config.worktree",
                "[branch \"feature\"]\n\tpushRemote = fork\n",
            ),
        ],
    );
    let gitdir = text(&main.join(".git/worktrees/wt-feature")).replace('\\', "/");
    let wt = repo(
        &t,
        "wt-feature",
        &[(".git", &format!("gitdir: {gitdir}\n")), ("src/a.ts", "")],
    );
    assert_eq!(find_repo_root(&wt.join("src")), Some(wt.clone()));
    assert_eq!(
        view(&wt),
        Some(RepoView {
            root: text(&wt),
            name: "wt-feature".into(),
            branch: "feature".into(),
            head: short(SHA_DEV),
            worktree: true,
            remotes: 2,
            push: Some(push_from(
                "fork",
                "feature",
                "git@github.com:me/widgets.git"
            )),
        })
    );
    let m = view(&main).expect("main");
    assert_eq!((m.worktree, m.branch.as_str()), (false, "main"));
    assert_eq!(m.push.expect("push").remote, "origin");
}

#[test]
fn ts_repo_fs_config_worktree_is_ignored_without_extensions_worktree_config() {
    let t = Tmp::new("fs");
    let config = format!("{ORIGIN}[remote \"fork\"]\n\turl = git@github.com:me/widgets.git\n");
    let main = repo(
        &t,
        "wtc-off-main",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/config", &config),
            (".git/worktrees/w/HEAD", "ref: refs/heads/feature\n"),
            (".git/worktrees/w/commondir", "../..\n"),
            (
                ".git/worktrees/w/config.worktree",
                "[branch \"feature\"]\n\tpushRemote = fork\n",
            ),
        ],
    );
    let gitdir = text(&main.join(".git/worktrees/w"));
    let wt = repo(&t, "wtc-off", &[(".git", &format!("gitdir: {gitdir}\n"))]);
    assert_eq!(
        view(&wt).and_then(|v| v.push).expect("push").remote,
        "origin"
    );
}

#[test]
fn ts_repo_fs_relative_gitdir_submodule_layout_resolves_against_the_folder_holding_git() {
    let t = Tmp::new("fs");
    repo(
        &t,
        "parent",
        &[
            (".git/HEAD", "ref: refs/heads/main\n"),
            (".git/modules/sub/HEAD", &format!("{SHA_MAIN}\n")),
            (
                ".git/modules/sub/config",
                "[remote \"origin\"]\n\turl = https://gitlab.com/grp/lib.git\n",
            ),
        ],
    );
    let sub = repo(
        &t,
        "parent/sub",
        &[(".git", "gitdir: ../.git/modules/sub\r\n")],
    );
    let v = view(&sub).expect("view");
    assert_eq!((v.worktree, v.head), (false, short(SHA_MAIN)));
    assert_eq!(
        v.push,
        Some(push_from("origin", "", "https://gitlab.com/grp/lib.git"))
    );
}

fn entry(section: &str, sub: Option<&str>, name: &str, value: Option<&str>) -> GitConfigEntry {
    GitConfigEntry {
        section: section.into(),
        sub: sub.map(Into::into),
        name: name.into(),
        value: value.map(Into::into),
    }
}

#[test]
fn ts_repo_fs_quoted_subsection_keeps_case_and_unescapes_legacy_subsection_is_lowercased() {
    let e = parse_git_config(
        "[Remote \"My \\\"Fork\\\" \\\\x\"]\n\tURL = a\n[Branch.Feature]\n\tRemote = b\n[branch \"\"]\n\tremote = c\n",
    );
    assert_eq!(
        e,
        [
            entry("remote", Some("My \"Fork\" \\x"), "url", Some("a")),
            entry("branch", Some("feature"), "remote", Some("b")),
            entry("branch", Some(""), "remote", Some("c")),
        ]
    );
}

#[test]
fn ts_repo_fs_comments_quotes_escapes_inner_blanks_bare_keys_continuation_key_on_the_header_line() {
    let text = [
        "# leading comment",
        "; another",
        "[core] editor = vim # trailing",
        "[x]",
        "  a =  one  two\t # c",
        "  b = \"keep # this ; too\"  ; gone",
        "  c = tab\\there \\\"q\\\" back\\\\slash",
        "  d = first \\",
        "    second",
        "  flag",
        "  e = \" lead\"",
        "  f =",
    ]
    .join("\r\n");
    let x = |name: &str, value: Option<&str>| entry("x", None, name, value);
    assert_eq!(
        parse_git_config(&text),
        [
            entry("core", None, "editor", Some("vim")),
            x("a", Some("one  two")),
            x("b", Some("keep # this ; too")),
            x("c", Some("tab\there \"q\" back\\slash")),
            x("d", Some("first     second")),
            x("flag", None),
            x("e", Some(" lead")),
            x("f", Some("")),
        ]
    );
}

#[test]
fn ts_repo_fs_a_syntax_error_stops_the_parse_keeping_what_came_before() {
    assert_eq!(
        parse_git_config("[a]\n\tk = v\n[broken\n\tz = 1\n"),
        [entry("a", None, "k", Some("v"))]
    );
    assert_eq!(parse_git_config("[a]\n\tk = \"open\n\tz = 1\n"), []);
}

#[test]
fn ts_repo_fs_push_config_z_emits_gits_z_get_regexp_stream_for_the_push_keys_only() {
    let e = parse_git_config(
        "[core]\n\tbare = false\n[remote \"Up\"]\n\turl = u\n\tpushurl = p\n\tfetch = f\n[branch \"Main\"]\n\tremote = Up\n\tpushRemote = Up\n\tmerge = refs/heads/main\n\trebase = true\n[remote]\n\tpushDefault = Up\n[push]\n\tdefault = current\n\tautoSetupRemote\n[include]\n\tpath = other\n",
    );
    assert_eq!(
        push_config_z(&e),
        "remote.Up.url\nu\0remote.Up.pushurl\np\0branch.Main.remote\nUp\0branch.Main.pushremote\nUp\0branch.Main.merge\nrefs/heads/main\0remote.pushdefault\nUp\0push.default\ncurrent\0"
    );
}

fn rules(more: &str) -> Vec<GitConfigEntry> {
    let base = [
        "[url \"git@github.com:\"]",
        "\tpushInsteadOf = https://github.com/",
        "[url \"git@github.com:acme-push/\"]",
        "\tpushInsteadOf = https://github.com/acme/",
        "[url \"https://mirror.example.com/\"]",
        "\tinsteadOf = https://github.com/",
        "[url \"https://gh.example/\"]",
        "\tinsteadOf = gh:",
    ]
    .join("\n");
    [parse_git_config(&base), parse_git_config(more)].concat()
}

#[test]
fn ts_repo_fs_pushurl_wins_and_gets_instead_of_never_push_instead_of() {
    let e = rules(
        "[remote \"o\"]\n\turl = https://github.com/acme/x.git\n\tpushurl = gh:acme/x.git\n\tpushurl = second\n",
    );
    assert_eq!(push_url_of(&e, "o"), "https://gh.example/acme/x.git");
}

#[test]
fn ts_repo_fs_url_the_longest_push_instead_of_beats_instead_of() {
    let e = rules(
        "[remote \"o\"]\n\turl = https://github.com/acme/x.git\n[remote \"z\"]\n\turl = https://github.com/zed/y.git\n",
    );
    assert_eq!(push_url_of(&e, "o"), "git@github.com:acme-push/x.git");
    assert_eq!(push_url_of(&e, "z"), "git@github.com:zed/y.git");
}

#[test]
fn ts_repo_fs_url_with_no_push_instead_of_match_falls_back_to_instead_of_then_to_itself() {
    let e = rules(
        "[remote \"o\"]\n\turl = gh:acme/x.git\n[remote \"p\"]\n\turl = https://gitlab.com/a/b.git\n",
    );
    assert_eq!(push_url_of(&e, "o"), "https://gh.example/acme/x.git");
    assert_eq!(push_url_of(&e, "p"), "https://gitlab.com/a/b.git");
    assert_eq!(push_url_of(&e, "missing"), "");
}

#[test]
fn ts_repo_fs_read_repo_view_applies_rewrites_from_an_injected_global_config_and_its_push_default()
{
    let t = Tmp::new("fs");
    t.write(
        "global-gitconfig",
        "[url \"git@github.com:\"]\n\tpushInsteadOf = https://github.com/\n[url \"git@github.com:acme-push/\"]\n\tpushInsteadOf = https://github.com/acme/\n[push]\n\tdefault = upstream\n",
    );
    let config =
        format!("{ORIGIN}[branch \"topic\"]\n\tremote = origin\n\tmerge = refs/heads/trunk\n");
    let root = repo(
        &t,
        "rewrites",
        &[
            (".git/HEAD", "ref: refs/heads/topic\n"),
            (".git/refs/heads/topic", &format!("{SHA_MAIN}\n")),
            (".git/config", &config),
        ],
    );
    let v = read_repo_view(
        &root,
        &[
            t.path().join("absent-xdg-config"),
            t.path().join("global-gitconfig"),
        ],
    );
    assert_eq!(
        v.and_then(|v| v.push),
        Some(push_from(
            "origin",
            "trunk",
            "git@github.com:acme-push/widgets.git"
        ))
    );
}

fn env_of<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |name| {
        vars.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| OsString::from(v))
    }
}

#[test]
fn ts_repo_fs_global_config_paths_follows_xdg_config_home_then_home_then_userprofile() {
    let xdg = text(&PathBuf::from("x").join("cfg"));
    assert_eq!(
        global_config_paths(env_of(&[("XDG_CONFIG_HOME", &xdg), ("HOME", "h")])),
        [
            PathBuf::from("x/cfg/git/config"),
            PathBuf::from("h/.gitconfig")
        ]
    );
    assert_eq!(
        global_config_paths(env_of(&[("USERPROFILE", "u"), ("HOME", "")])),
        [
            PathBuf::from("u/.config/git/config"),
            PathBuf::from("u/.gitconfig")
        ]
    );
}

// ---- characterization ----

#[test]
fn char_repo_fs_debug_prints_no_config_value_or_subsection() {
    let e = parse_git_config(
        "[url \"https://hunter1@h/\"]\n\tinsteadOf = hunter2:\n[http]\n\textraheader = Authorization: hunter3\n",
    );
    assert_eq!(e.len(), 2);
    assert!(!format!("{e:?}").contains("hunter"), "{e:?}");
}

#[test]
fn char_repo_fs_a_head_cannot_point_the_reader_outside_the_git_dir() {
    let t = Tmp::new("fs");
    t.write("secret", SHA_MAIN);
    for (name, head) in [
        ("dots", "ref: refs/../../../secret\n"),
        ("absolute", "ref: /etc/hostname\n"),
    ] {
        let root = repo(&t, name, &[(".git/HEAD", head)]);
        assert_eq!(view(&root).expect("view").head, "", "{name}");
    }
}

#[test]
fn char_repo_fs_symbolic_refs_stop_after_five_hops() {
    let t = Tmp::new("fs");
    let root = repo(
        &t,
        "loop",
        &[
            (".git/HEAD", "ref: refs/heads/a\n"),
            (".git/refs/heads/a", "ref: refs/heads/b\n"),
            (".git/refs/heads/b", "ref: refs/heads/a\n"),
        ],
    );
    let v = view(&root).expect("view");
    assert_eq!((v.branch.as_str(), v.head.as_str()), ("a", ""));
}

/// A FIFO where git keeps a file must not hang the chip: opening it never blocks and it is not read.
#[cfg(unix)]
#[test]
fn char_repo_fs_a_fifo_head_is_refused_without_blocking() {
    let t = Tmp::new("fs");
    let root = repo(&t, "fifo", &[(".git/config", ORIGIN)]);
    let made = std::process::Command::new("mkfifo")
        .arg(root.join(".git/HEAD"))
        .status()
        .expect("mkfifo");
    assert!(made.success(), "mkfifo failed");
    assert_eq!(view(&root), None);
}

#[test]
fn char_repo_fs_an_oversized_file_reads_as_absent() {
    let t = Tmp::new("fs");
    let root = repo(&t, "huge", &[(".git/config", ORIGIN)]);
    let head = std::fs::File::create(root.join(".git/HEAD")).expect("create");
    head.set_len(64 * 1024 * 1024 + 1).expect("sparse");
    assert_eq!(view(&root), None);
}
