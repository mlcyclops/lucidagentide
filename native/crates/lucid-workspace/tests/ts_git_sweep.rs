// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/git_sweep.test.ts (`ts_`), plus characterization tests (`char_`).
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]

use lucid_workspace::git_sweep::SweepKind::{AddAll, AddUpdate, CommitAll, StashAll};
use lucid_workspace::git_sweep::*;

fn owner(id: &str, name: &str) -> Owner {
    Owner {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}
fn me() -> Owner {
    owner("master", "Hub")
}
fn a() -> Owner {
    owner("lane-a", "Alpha")
}
fn b() -> Owner {
    owner("lane-b", "Bravo")
}
fn dirty(path: &str, owner: Option<Owner>) -> DirtyFile {
    DirtyFile {
        path: path.to_owned(),
        owner,
    }
}

fn kinds(cmd: &str) -> Vec<SweepKind> {
    git_sweeps(cmd).iter().map(|s| s.kind).collect()
}

fn sweep(kind: SweepKind, text: &str, dir: Option<&str>, paths: Option<&[&str]>) -> GitSweep {
    GitSweep {
        kind,
        text: text.to_owned(),
        dir: dir.map(str::to_owned),
        paths: paths.map(|p| p.iter().map(|s| (*s).to_owned()).collect()),
    }
}

fn dir_of(cmd: &str) -> Option<String> {
    git_sweeps(cmd).remove(0).dir
}

#[test]
fn ts_git_sweep_git_add_a_in_a_compound_command_with_the_segment_text() {
    assert_eq!(
        git_sweeps("git add -A && git commit -m x"),
        [sweep(AddAll, "git add -A", None, None)]
    );
}

#[test]
fn ts_git_sweep_add_sweeps_dot_all_u_update_root_clustered_flags() {
    assert_eq!(kinds("git add . "), [AddAll]);
    assert_eq!(kinds("git add --all"), [AddAll]);
    assert_eq!(kinds("git add -u"), [AddUpdate]);
    assert_eq!(kinds("git add --update src"), [AddUpdate]);
    assert_eq!(kinds("git add :/"), [AddAll]);
    assert_eq!(kinds("git add -vA"), [AddAll]);
}

#[test]
fn ts_git_sweep_git_add_with_explicit_paths_is_not_a_sweep() {
    assert_eq!(kinds("git add src/a.ts"), []);
    assert_eq!(kinds("git add -v src/a.ts src/b.ts"), []);
    assert_eq!(kinds("git add -- src/a.ts"), []);
}

#[test]
fn ts_git_sweep_commit_a_in_its_spellings_plain_commit_m_is_not() {
    assert_eq!(kinds("git commit -am msg"), [CommitAll]);
    assert_eq!(kinds("git commit -qa -m x"), [CommitAll]);
    assert_eq!(kinds("git commit --all -m x"), [CommitAll]);
    assert_eq!(kinds("git commit -a"), [CommitAll]);
    assert_eq!(kinds("git commit -m x"), []);
    assert_eq!(kinds("git commit --amend --author=me -m x"), []);
}

#[test]
fn ts_git_sweep_a_c_directory_rides_the_sweep_so_the_gate_resolves_the_checkout() {
    assert_eq!(
        git_sweeps("git -C /repo add --all"),
        [sweep(AddAll, "git -C /repo add --all", Some("/repo"), None)]
    );
    assert_eq!(dir_of("git -Csub commit -am x").as_deref(), Some("sub"));
    // the last one wins, as in git
    assert_eq!(dir_of("git -C a -C b add .").as_deref(), Some("b"));
    assert_eq!(dir_of("git add -A"), None);
}

#[test]
fn ts_git_sweep_global_options_before_the_subcommand_are_skipped() {
    assert_eq!(kinds("git -C /repo add --all"), [AddAll]);
    assert_eq!(
        kinds("git -c user.name=x -C /repo --no-pager commit -am wip"),
        [CommitAll]
    );
    assert_eq!(
        kinds("git --git-dir=/repo/.git --work-tree /repo add ."),
        [AddAll]
    );
}

#[test]
fn ts_git_sweep_stash_bare_push_save_sweep_pathspec_forms_and_other_subcommands_do_not() {
    assert_eq!(kinds("git stash"), [StashAll]);
    assert_eq!(kinds("git stash push"), [StashAll]);
    assert_eq!(kinds("git stash push -m wip"), [StashAll]);
    assert_eq!(kinds("git stash -u"), [StashAll]);
    assert_eq!(kinds("git stash save 'work in progress'"), [StashAll]);
    assert_eq!(kinds("git stash push -- a.ts"), []);
    assert_eq!(kinds("git stash push a.ts"), []);
    assert_eq!(kinds("git stash -- a.ts"), []);
    assert_eq!(kinds("git stash list"), []);
    assert_eq!(kinds("git stash pop"), []);
    assert_eq!(kinds("git stash show -p"), []);
}

#[test]
fn ts_git_sweep_first_token_must_be_git_or_a_path_to_git() {
    assert_eq!(kinds("echo git add -A"), []);
    assert_eq!(kinds("/usr/bin/git add -A"), [AddAll]);
    assert_eq!(
        kinds(r#""C:\Program Files\Git\bin\git.exe" add -A"#),
        [AddAll]
    );
    assert_eq!(
        kinds(r"'C:\Program Files\Git\bin\git.exe' add -A"),
        [AddAll]
    );
    assert_eq!(kinds("GIT_AUTHOR_NAME=x git add -A"), [AddAll]);
}

#[test]
fn ts_git_sweep_quotes_keep_separators_from_splitting_multiple_sweeps_are_all_reported() {
    assert_eq!(
        kinds(r#"git commit -m "fix; git add -A && more" src/a.ts"#),
        []
    );
    assert_eq!(
        kinds("git add -A; git commit -am 'a && b'"),
        [AddAll, CommitAll]
    );
    assert_eq!(kinds("git status\ngit stash\n"), [StashAll]);
    assert_eq!(kinds("(cd sub && git add .)"), [AddAll]);
}

#[test]
fn ts_git_sweep_non_git_and_read_only_git_commands_produce_nothing() {
    assert_eq!(kinds("bun test"), []);
    assert_eq!(kinds("git status --short | cat"), []);
    assert_eq!(kinds("git"), []);
    assert_eq!(kinds(""), []);
}

#[test]
fn ts_git_sweep_env_command_nohup_and_nice_in_front_of_git_do_not_hide_a_sweep() {
    assert_eq!(kinds("env GIT_OPTIONAL_LOCKS=0 git add -A"), [AddAll]);
    assert_eq!(kinds("env -u HOME -i git add ."), [AddAll]);
    assert_eq!(kinds("command git commit -am save"), [CommitAll]);
    assert_eq!(kinds("A=1 env B=2 command git stash"), [StashAll]);
    assert_eq!(kinds("nohup nice -n 5 git add --all"), [AddAll]);
}

#[test]
fn ts_git_sweep_a_lookup_runs_nothing_an_unfollowable_wrapper_form_is_a_sweep() {
    assert_eq!(kinds("command -v git"), []);
    assert_eq!(kinds(r#"env -S "git add -A""#), [AddAll]);
    assert_eq!(kinds(r#"env -S "echo hi""#), []);
}

#[test]
fn ts_git_sweep_add_with_plain_paths_carries_them_as_the_scope_wide_pathspecs_do_not() {
    assert_eq!(
        git_sweeps("git add -u -- src/mine.ts"),
        [sweep(
            AddUpdate,
            "git add -u -- src/mine.ts",
            None,
            Some(&["src/mine.ts"])
        )]
    );
    assert_eq!(
        git_sweeps("git add -A docs src/x.ts")[0].paths.as_deref(),
        Some(&["docs".to_owned(), "src/x.ts".to_owned()][..])
    );
    assert_eq!(git_sweeps("git add -u .")[0].paths, None);
    // a glob's reach is not bounded by a path check
    assert_eq!(kinds("git add 'src/*.ts'"), [AddAll]);
}

fn add_all() -> Vec<GitSweep> {
    git_sweeps("git add -A")
}

#[test]
fn ts_git_sweep_no_sweeps_allowed_even_with_foreign_dirty_files() {
    assert_eq!(
        sweep_decision(&[], &me(), &[dirty("a.ts", Some(a()))]),
        None
    );
}

#[test]
fn ts_git_sweep_sweeps_over_only_my_files_and_unowned_files_allowed() {
    let files = [dirty("mine.ts", Some(me())), dirty("README.md", None)];
    assert_eq!(sweep_decision(&add_all(), &me(), &files), None);
}

#[test]
fn ts_git_sweep_sweeps_over_foreign_files_blocked_with_owners_files_warning_and_git_add() {
    let files = [
        dirty("src/z.ts", Some(a())),
        dirty("src/a.ts", Some(a())),
        dirty("docs/b.md", Some(b())),
        dirty("src/mine two.ts", Some(me())),
        dirty("src/mine.ts", Some(me())),
        dirty("README.md", None),
    ];
    let reason = sweep_decision(&add_all(), &me(), &files).unwrap();
    assert!(reason.starts_with("Refused: `git add -A`"));
    assert!(reason.contains(r#"- "Alpha" (lane-a): src/a.ts, src/z.ts"#));
    assert!(reason.contains(r#"- "Bravo" (lane-b): docs/b.md"#));
    assert!(reason.find("Alpha") < reason.find("Bravo"));
    assert!(reason.contains("Warning: unowned dirty files"));
    assert!(reason.contains("README.md"));
    assert!(reason.ends_with(
        r#"Stage explicit paths you own instead: git add "src/mine two.ts" src/mine.ts"#
    ));
    assert!(!reason.contains(['\u{2013}', '\u{2014}']));
}

#[test]
fn ts_git_sweep_blocked_with_no_owned_edits_of_my_own() {
    let reason = sweep_decision(&add_all(), &me(), &[dirty("a.ts", Some(a()))]).unwrap();
    assert!(reason.ends_with(
        "Stage explicit paths you own instead: you have no recorded edits in this checkout"
    ));
    assert!(!reason.contains("Warning"));
}

#[test]
fn ts_git_sweep_caps_8_files_per_owner_8_unowned_12_of_mine() {
    let mut files: Vec<DirtyFile> = (0..10)
        .map(|i| dirty(&format!("a/{i}.ts"), Some(a())))
        .collect();
    files.extend((0..11).map(|i| dirty(&format!("u/{i:02}.ts"), None)));
    files.extend((0..14).map(|i| dirty(&format!("m/{i:02}.ts"), Some(me()))));
    let reason = sweep_decision(&add_all(), &me(), &files).unwrap();
    assert!(reason.contains("a/7.ts (+2 more)"));
    assert!(reason.contains("u/07.ts (+3 more)"));
    assert!(reason.contains("m/11.ts"));
    assert!(!reason.contains("m/12.ts"));
}

#[test]
fn char_git_sweep_names_and_files_order_by_utf16_units_as_js_does() {
    // U+10000 sorts before U+FF21 in UTF-16 units, after it by code point.
    let files = [
        dirty("\u{ff21}", Some(owner("x", "\u{ff21}"))),
        dirty("\u{10000}", Some(owner("y", "\u{10000}"))),
        dirty("\u{ff21}", None),
        dirty("\u{10000}", None),
    ];
    let reason = sweep_decision(&add_all(), &me(), &files).unwrap();
    assert!(reason.find("(y)") < reason.find("(x)"), "{reason}");
    assert!(
        reason.contains("likely the operator): \u{10000}, \u{ff21}"),
        "{reason}"
    );
}

#[test]
fn char_git_sweep_a_sweep_serializes_to_the_ts_shape() {
    assert_eq!(
        serde_json::to_string(&git_sweeps("git -C r add -u x")).unwrap(),
        r#"[{"kind":"add-update","text":"git -C r add -u x","dir":"r","paths":["x"]}]"#
    );
    assert_eq!(
        serde_json::to_string(&git_sweeps("git stash")).unwrap(),
        r#"[{"kind":"stash-all","text":"git stash"}]"#
    );
}

#[test]
fn char_git_sweep_debug_does_not_print_the_command_line() {
    let sweeps = git_sweeps("git -c http.extraHeader='Authorization: Basic c2VjcmV0' add -A");
    assert_eq!(kinds_of(&sweeps), [AddAll]);
    let debug = format!("{sweeps:?}");
    assert!(!debug.contains("c2VjcmV0"), "{debug}");
}

#[test]
fn ts_git_sweep_names_git_and_the_subcommand_never_the_rest_of_the_command_line() {
    let refusal =
        |cmd: &str| sweep_decision(&git_sweeps(cmd), &me(), &[dirty("a.ts", Some(a()))]).unwrap();
    for (cmd, named) in [
        (
            "git commit -am \"note tok-123\" -- src/x.ts",
            "git commit -a",
        ),
        ("TOKEN=tok-123 git add -A", "git add -A"),
        (
            "git -c http.extraHeader='Authorization: tok-123' add -u",
            "git add -u",
        ),
        ("git -C /tok-123 stash", "git stash"),
    ] {
        let text = refusal(cmd);
        assert!(!text.contains("tok-123"), "{text}");
        assert!(text.starts_with(&format!("Refused: `{named}` ")), "{text}");
    }
}

fn kinds_of(sweeps: &[GitSweep]) -> Vec<SweepKind> {
    sweeps.iter().map(|s| s.kind).collect()
}

// ── stricter than the original: redirections, comments and continued lines ─

#[test]
fn char_git_sweep_a_redirection_is_no_path_and_no_argument() {
    for cmd in [
        "git add -A 2>&1 | tail",
        "git add -A >/dev/null",
        "git add -A > /dev/null 2>&1",
        "git add >out -A",
        "git add &>/dev/null -A",
        "git add -A 2>> log >&-",
        "git add -A >| log",
        "git add -A <<< x",
        "git add -A > >(tee log)",
        "git add -A {fd}>f",
    ] {
        let sweeps = git_sweeps(cmd);
        assert_eq!(kinds_of(&sweeps), [AddAll], "{cmd}");
        assert_eq!(sweeps[0].paths, None, "{cmd}");
    }
    assert_eq!(kinds("git stash 2>&1"), [StashAll]);
    assert_eq!(kinds("git stash >/dev/null && git status"), [StashAll]);
    assert_eq!(kinds("git add a.ts 2>&1"), []);
    // A digit that is a word of its own, or a quoted sign, is a path.
    for (cmd, path) in [
        ("git add -A 2 >x", "2"),
        ("git add -A '2'>x", "2"),
        ("git add -A {a,b}>x", "{a,b}"),
        ("git add -A 'a>b'", "a>b"),
        (r"git add -A a\>b", "a>b"),
    ] {
        assert_eq!(
            git_sweeps(cmd)[0].paths.as_deref(),
            Some(&[path.to_owned()][..]),
            "{cmd}"
        );
    }
}

#[test]
fn char_git_sweep_a_comment_is_not_read() {
    let sweeps = git_sweeps("git add -A # all; it's fine\ngit stash");
    assert_eq!(kinds_of(&sweeps), [AddAll, StashAll]);
    assert_eq!(sweeps[0].paths, None);
    assert_eq!(kinds("# git add -A"), []);
    assert_eq!(kinds("git status;# git add -A"), []);
    let named = git_sweeps("git add -A a#b '#c' \\#d");
    assert_eq!(named[0].paths.as_ref().map(Vec::len), Some(3));
}

#[test]
fn char_git_sweep_a_continued_line_is_one_line() {
    for cmd in [
        "git add \\\n -A",
        "git add -\\\nA",
        "git \\\nadd \"-\\\nA\"",
    ] {
        let sweeps = git_sweeps(cmd);
        assert_eq!(kinds_of(&sweeps), [AddAll], "{cmd:?}");
        assert_eq!(sweeps[0].paths, None, "{cmd:?}");
    }
}
