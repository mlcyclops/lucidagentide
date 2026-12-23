// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/repo_identity.test.ts plus characterization tests.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
use lucid_workspace::repo_identity::*;
use serde_json::json;

fn cfg_of(entries: &[(&str, &str)]) -> PushConfig {
    let out: String = entries
        .iter()
        .flat_map(|(k, v)| [*k, "\n", v, "\0"])
        .collect();
    parse_git_config_z(&out)
}

const BASE: [(&str, &str); 4] = [
    ("remote.origin.url", "https://github.com/me/fork.git"),
    ("remote.upstream.url", "https://github.com/org/repo.git"),
    ("branch.Feat/X.remote", "upstream"),
    ("branch.Feat/X.merge", "refs/heads/main"),
];

fn base_and<'a>(more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    [&BASE[..], more].concat()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "compared against push_target's Option"
)]
fn target(remote: &str, branch: &str) -> Option<PushTarget> {
    Some(PushTarget {
        remote: remote.to_owned(),
        branch: branch.to_owned(),
    })
}

#[test]
fn ts_repo_identity_the_branchs_upstream_remote_same_named_branch_under_the_default_push_default() {
    assert_eq!(
        push_target(&cfg_of(&BASE), "Feat/X"),
        target("upstream", "Feat/X")
    );
}

#[test]
fn ts_repo_identity_push_default_upstream_pushes_to_the_tracked_branch() {
    let cfg = cfg_of(&base_and(&[("push.default", "upstream")]));
    assert_eq!(push_target(&cfg, "Feat/X"), target("upstream", "main"));
}

#[test]
fn ts_repo_identity_remote_push_default_beats_the_upstream_remote_branch_push_remote_beats_both() {
    let a = cfg_of(&base_and(&[("remote.pushdefault", "origin")]));
    assert_eq!(
        push_target(&a, "Feat/X").map(|t| t.remote),
        Some("origin".into())
    );
    let b = cfg_of(&base_and(&[
        ("remote.pushdefault", "upstream"),
        ("branch.Feat/X.pushremote", "origin"),
    ]));
    assert_eq!(
        push_target(&b, "Feat/X").map(|t| t.remote),
        Some("origin".into())
    );
}

#[test]
fn ts_repo_identity_no_upstream_falls_back_to_origin_then_to_the_only_remote() {
    assert_eq!(
        push_target(&cfg_of(&BASE), "other"),
        target("origin", "other")
    );
    let one = cfg_of(&[("remote.gh.url", "git@github.com:a/b.git")]);
    assert_eq!(push_target(&one, "main"), target("gh", "main"));
}

#[test]
fn ts_repo_identity_no_remote_or_a_branch_tracking_the_local_repo_pushes_nowhere() {
    assert_eq!(push_target(&cfg_of(&[]), "main"), None);
    let two = cfg_of(&[("remote.a.url", "x"), ("remote.b.url", "y")]);
    assert_eq!(push_target(&two, "main"), None);
    let dot = cfg_of(&base_and(&[("branch.main.remote", ".")]));
    assert_eq!(push_target(&dot, "main"), None);
}

#[test]
fn ts_repo_identity_a_detached_head_still_names_the_remote_with_no_branch() {
    assert_eq!(push_target(&cfg_of(&BASE), ""), target("origin", ""));
}

#[test]
fn ts_repo_identity_a_token_in_the_url_is_dropped_the_web_page_is_the_plain_repo() {
    let p = push_from(
        "origin",
        "main",
        "https://x-access-token:ghp_secret@github.com/emertins/JanelleSEO.git",
    );
    assert!(
        !serde_json::to_string(&p)
            .expect("serializes")
            .contains("ghp_secret")
    );
    assert!(!format!("{p:?}").contains("ghp_secret"));
    assert_eq!(p.provider.as_str(), "github");
    assert_eq!(
        (p.owner.as_str(), p.repo.as_str(), p.web_url.as_str()),
        (
            "emertins",
            "JanelleSEO",
            "https://github.com/emertins/JanelleSEO"
        )
    );
}

#[test]
fn ts_repo_identity_an_ssh_host_alias_still_links_to_github_com() {
    assert_eq!(
        push_from("origin", "", "git@github.com-work:org/app.git").web_url,
        "https://github.com/org/app"
    );
}

fn view(remotes: usize, push: Option<RepoPush>) -> RepoView {
    RepoView {
        root: "C:/r".into(),
        name: "r".into(),
        branch: "main".into(),
        head: "abc".into(),
        worktree: false,
        remotes,
        push,
    }
}

#[test]
fn ts_repo_identity_a_local_path_remote_is_named_by_its_folder_and_says_so() {
    let v = view(1, Some(push_from("mirror", "main", "D:\\mirrors\\app.git")));
    assert_eq!(v.push.as_ref().map(|p| p.host.as_str()), Some(""));
    assert_eq!(push_label(&v), "mirror, a folder on disk (main)");
}

#[test]
fn ts_repo_identity_no_remote_reads_as_local_only_remotes_without_a_target_read_differently() {
    assert_eq!(push_label(&view(0, None)), "Local only: no remote");
    assert_eq!(push_label(&view(2, None)), "No push target for this branch");
}

#[expect(clippy::fn_params_excessive_bools, reason = "test table helper")]
fn touch(path: &str, strong: bool) -> ToolTouch {
    ToolTouch {
        path: path.to_owned(),
        strong,
    }
}

#[test]
fn ts_repo_identity_edits_writes_and_commands_are_strong_reads_and_searches_weak_other_kinds_nothing()
 {
    assert_eq!(
        tool_call_touches(&json!({"kind": "edit", "locations": [{"path": "C:\\r\\a.ts"}]})),
        [touch("C:\\r\\a.ts", true)]
    );
    assert_eq!(
        tool_call_touches(&json!({"kind": "read", "rawInput": {"path": "src/a.ts:10-40"}})),
        [touch("src/a.ts", false)]
    );
    assert_eq!(
        tool_call_touches(&json!({"kind": "other", "rawInput": {"path": "C:\\r"}})),
        []
    );
    assert_eq!(
        tool_call_touches(&json!({"kind": "fetch", "rawInput": {"url": "https://x"}})),
        []
    );
    assert_eq!(
        tool_call_touches(&json!({"kind": "toString", "rawInput": {"path": "C:\\r"}})),
        []
    );
}

#[test]
fn ts_repo_identity_a_commands_cwd_input_and_the_folder_its_text_changes_into_both_count() {
    let t = tool_call_touches(&json!({
        "kind": "execute",
        "rawInput": {"command": "cd \"D:\\src\\app\" && git status", "cwd": "E:\\w"}
    }));
    let mut paths: Vec<&str> = t.iter().map(|x| x.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["D:\\src\\app", "E:\\w"]);
}

#[test]
fn ts_repo_identity_internal_urls_and_xd_devices_are_not_paths_globs_keep_their_folder_lists_split()
{
    assert_eq!(
        tool_call_touches(
            &json!({"kind": "execute", "rawInput": {"path": "xd://ast_edit", "content": "{}"}})
        ),
        []
    );
    let t = tool_call_touches(
        &json!({"kind": "search", "rawInput": {"path": "src/**/*.ts; test/**/*.ts"}}),
    );
    let paths: Vec<&str> = t.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(paths, ["src", "test"]);
}

#[test]
fn ts_repo_identity_clean_tool_path_keeps_drive_letters_and_unc_roots_drops_selectors() {
    assert_eq!(clean_tool_path("C:\\a\\b.ts:12"), "C:\\a\\b.ts");
    assert_eq!(
        clean_tool_path("//FastNas/Data/x/y.md:raw"),
        "//FastNas/Data/x/y.md"
    );
    assert_eq!(clean_tool_path("C:"), "C:");
    assert_eq!(clean_tool_path("local://PLAN.md"), "");
    assert_eq!(clean_tool_path("file:///C:/a/b.txt"), "C:/a/b.txt");
}

#[test]
fn ts_repo_identity_command_dir_reads_cd_and_git_c_nothing_else() {
    assert_eq!(command_dir("cd /srv/app && make"), "/srv/app");
    assert_eq!(
        command_dir("git -c safe.directory=* -C 'D:\\x y' log"),
        "D:\\x y"
    );
    assert_eq!(command_dir("echo cd /tmp"), "");
}

// ---- characterization ----

#[test]
fn char_repo_identity_a_credential_url_without_a_path_is_named_by_the_remote() {
    for url in [
        "https://user:hunter2@example.com",
        "https://hunter2@example.com/",
        "https://example.com?token=hunter2",
        "ssh://git:hunter2@host#x",
    ] {
        let p = push_from("origin", "main", url);
        assert_eq!(p.repo, "origin", "{url}");
        assert!(
            !serde_json::to_string(&p)
                .expect("serializes")
                .contains("hunter2")
        );
    }
}

#[test]
fn char_repo_identity_debug_never_prints_configured_urls() {
    let cfg = cfg_of(&[
        ("remote.origin.url", "https://u:hunter2@h.example/o/r"),
        ("remote.origin.pushurl", "https://u:hunter3@h.example/o/r"),
        ("branch.main.remote", "https://u:hunter4@h.example/o/r"),
        ("remote.pushdefault", "https://u:hunter5@h.example/o/r"),
    ]);
    let text = format!(
        "{cfg:?} {:?} {:?}",
        cfg.remotes["origin"], cfg.branches["main"]
    );
    assert!(!text.contains("hunter"), "{text}");
}

#[test]
fn char_repo_identity_config_first_url_wins_last_scalar_wins() {
    let cfg = cfg_of(&[
        ("remote.a.b.url", "one"),
        ("remote.a.b.url", "two"),
        ("Remote.PushDefault", "x"),
        ("remote.pushdefault", "y"),
        ("push.default", "UPSTREAM"),
        ("remote..url", "nameless"),
        ("branch.m.merge", ""),
        ("nodots", "v"),
    ]);
    assert_eq!(cfg.remotes.len(), 1);
    assert_eq!(cfg.remotes["a.b"].url.as_deref(), Some("one"));
    assert_eq!(cfg.push_default.as_deref(), Some("y"));
    assert_eq!(cfg.push_mode.as_deref(), Some("upstream"));
    assert!(cfg.branches.is_empty());
}

#[test]
fn char_repo_identity_an_undecodable_file_url_is_not_a_path() {
    assert_eq!(clean_tool_path("file:///a%zz"), "");
    assert_eq!(clean_tool_path("file:///a%c3"), "");
    assert_eq!(clean_tool_path("file:///a%ed%a0%80"), "");
    assert_eq!(
        clean_tool_path("file://localhost/srv/a%20b%c3%a9.txt"),
        "/srv/a b\u{e9}.txt"
    );
}

#[test]
fn char_repo_identity_a_truthy_non_object_raw_input_hides_input() {
    let hidden = json!({"kind": "edit", "rawInput": "x", "input": {"path": "a"}});
    assert_eq!(tool_call_touches(&hidden), []);
    for falsy in [json!(null), json!(0), json!(""), json!(false)] {
        let u = json!({"kind": "edit", "rawInput": falsy, "input": {"path": "a"}});
        assert_eq!(tool_call_touches(&u), [touch("a", true)]);
    }
    assert_eq!(tool_call_touches(&json!("edit")), []);
}

#[test]
fn char_repo_identity_tooltip_and_chip() {
    let v = RepoView {
        worktree: true,
        branch: String::new(),
        ..view(1, Some(push_from("origin", "", "https://github.com/o/a|b")))
    };
    assert_eq!(repo_chip(&v), "r \u{b7} @abc");
    let ctx = RepoContext {
        cwd: "/w".into(),
        repo: Some(v.clone()),
        source: Some(RepoSource::Activity),
        others: vec![view(0, None)],
    };
    let tip = repo_tooltip(&v, &ctx);
    assert_eq!(tip.title, "r (worktree)");
    assert_eq!(
        tip.body,
        "C:/r\nBranch: detached at abc\nPushes to: GitHub o/a/b\nhttps://github.com/o/a/b\n\
         Known from the files this session changed\nSession folder: /w\nAlso touched: r"
    );
    assert_eq!(hosted_repo(Some(&ctx)), Some(&v));
    assert_eq!(hosted_repo(None), None);
}
