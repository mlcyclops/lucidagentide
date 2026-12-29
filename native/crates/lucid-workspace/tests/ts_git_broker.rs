// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/git_broker.test.ts (every test.each row is its own test) plus characterization tests.
#![expect(
    missing_docs,
    clippy::assert_is_empty,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::semicolon_if_nothing_returned,
    reason = "test file: lints not enforced on tests"
)]
use lucid_workspace::git_broker::*;
use std::collections::BTreeMap;

const WS: &str = "C:\\Users\\U\\ws";

fn plan(argv: &[&str]) -> Result<GitPlan, String> {
    plan_git_call(argv, WS, WS)
}
fn plan_in(argv: &[&str], cwd: &str) -> Result<GitPlan, String> {
    plan_git_call(argv, cwd, WS)
}
fn refused(argv: &[&str]) -> Option<String> {
    plan(argv).err()
}
fn refused_in(argv: &[&str], cwd: &str) -> Option<String> {
    plan_in(argv, cwd).err()
}
fn ok(argv: &[&str]) -> GitPlan {
    plan(argv).unwrap_or_else(|e| panic!("{argv:?} refused: {e}"))
}
fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

// ---- subcommands ----

#[test]
fn ts_git_broker_only_built_in_allowlisted_subcommands_run_no_aliases_external_git_commands_or_global_options()
 {
    assert!(plan(&["status"]).is_ok());
    assert!(
        refused(&["st"])
            .unwrap()
            .contains("not one of the git subcommands")
    );
    assert!(
        refused(&["lfs", "install"])
            .unwrap()
            .contains("not one of the git subcommands")
    );
    assert!(
        refused(&["submodule", "update"])
            .unwrap()
            .contains("not one of the git subcommands")
    );
    assert!(
        refused(&["-c", "core.fsmonitor=calc", "status"])
            .unwrap()
            .contains("global options")
    );
    assert!(
        refused(&["-C", "C:\\other", "status"])
            .unwrap()
            .contains("global options")
    );
    assert!(plan(&["--version"]).is_ok());
}

// ---- options that make git run a program (one test per row) ----

macro_rules! denied_rows {
    ($($name:ident => [$($a:expr),*]),* $(,)?) => { $(
        #[test]
        fn $name() { assert!(refused(&[$($a),*]).is_some()); }
    )* };
}
denied_rows! {
    ts_git_broker_rebase_x_calc_main_is_refused => ["rebase", "-x", "calc", "main"],
    ts_git_broker_rebase_ix_calc_main_is_refused => ["rebase", "-ix", "calc", "main"],
    ts_git_broker_rebase_exec_calc_main_is_refused => ["rebase", "--exec=calc", "main"],
    ts_git_broker_grep_ocalc_x_is_refused => ["grep", "-Ocalc", "x"],
    ts_git_broker_grep_open_files_in_pager_calc_x_is_refused => ["grep", "--open-files-in-pager=calc", "x"],
    ts_git_broker_clone_c_core_fsmonitor_calc_is_refused => ["clone", "-c", "core.fsmonitor=calc", "https://h/r"],
    ts_git_broker_clone_config_core_fsmonitor_calc_is_refused => ["clone", "--config=core.fsmonitor=calc", "https://h/r"],
    ts_git_broker_clone_u_calc_is_refused => ["clone", "-u", "calc", "https://h/r"],
    ts_git_broker_fetch_upload_pack_calc_origin_is_refused => ["fetch", "--upload-pack=calc", "origin"],
    ts_git_broker_push_receive_pack_calc_origin_is_refused => ["push", "--receive-pack=calc", "origin"],
    ts_git_broker_clone_template_t_is_refused => ["clone", "--template=t", "https://h/r"],
    ts_git_broker_pull_recurse_submodules_is_refused => ["pull", "--recurse-submodules"],
}

#[test]
fn ts_git_broker_the_same_letters_stay_usable_where_they_are_harmless() {
    assert!(plan(&["commit", "-am", "x"]).is_ok());
    assert!(plan(&["log", "-x"]).is_ok());
    assert!(plan(&["push", "-u", "origin", "main"]).is_ok());
}

// ---- paths stay inside the workspace (one test per row) ----

macro_rules! outside_rows {
    ($($name:ident => [$($a:expr),*]),* $(,)?) => { $(
        #[test]
        fn $name() { assert!(refused(&[$($a),*]).unwrap().contains("outside the workspace")); }
    )* };
}
outside_rows! {
    ts_git_broker_diff_no_index_ssh_key_is_refused => ["diff", "--no-index", "C:\\Users\\U\\.ssh\\id_rsa", "a.txt"],
    ts_git_broker_commit_f_parent_secret_is_refused => ["commit", "-F", "..\\..\\secret.txt"],
    ts_git_broker_log_output_startup_bat_is_refused => ["log", "--output=C:\\Users\\U\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\x.bat"],
    ts_git_broker_format_patch_o_parent_out_is_refused => ["format-patch", "-o", "..\\out", "HEAD~1"],
    ts_git_broker_apply_unc_patch_is_refused => ["apply", "\\\\server\\share\\p.patch"],
    ts_git_broker_diff_no_index_drive_relative_is_refused => ["diff", "--no-index", "D:secret", "a"],
    ts_git_broker_clone_into_another_drive_is_refused => ["clone", "https://h/r", "C:\\elsewhere"],
}

#[test]
fn ts_git_broker_paths_refs_urls_and_messages_inside_the_workspace_pass() {
    assert!(plan(&["add", "src\\a.ts", "docs/b.md"]).is_ok());
    assert!(plan(&["diff", "origin/main..HEAD", "--", "src"]).is_ok());
    assert!(plan_in(&["show", "HEAD:../x"], &format!("{WS}\\src")).is_ok());
    assert!(plan(&["commit", "-m", "move C:\\temp handling"]).is_ok());
    assert!(plan(&["clone", "https://github.com/o/r.git", "vendor\\r"]).is_ok());
    assert_eq!(refused_in(&["add", ".."], &format!("{WS}\\sub")), None);
    assert!(
        refused(&["add", ".."])
            .unwrap()
            .contains("outside the workspace")
    );
}

// ---- P-SANDBOX.21 amendment 2 ----

const LANE: &str = "D:\\lanes\\lane-1";

fn lane_folder(id: &str) -> Option<LaneGitScope> {
    match id {
        "lane-1" => Some(LaneGitScope {
            folder: LANE.into(),
            worktree: None,
        }),
        "lane-2" => Some(LaneGitScope {
            folder: format!("{WS}\\sub"),
            worktree: None,
        }),
        _ => None,
    }
}

/// The plan as dev.ts runs it: the scope picks the workspace, then the broker plans inside it.
fn lane_call(
    lane_id: Option<&str>,
    argv: &[&str],
    cwd: &str,
    target: Option<&str>,
) -> Option<String> {
    let target = target.unwrap_or(lane_id.unwrap_or("master"));
    match broker_scope(
        BrokerCall {
            lane_id,
            target,
            cwd,
        },
        &lane_folder,
        WS,
    ) {
        Err(reason) => Some(reason),
        Ok(scope) => plan_git_call(argv, cwd, &scope.workspace).err(),
    }
}

#[test]
fn ts_git_broker_a_a_lane_outside_the_main_workspace_runs_git_in_its_own_folder() {
    let sc = broker_scope(
        BrokerCall {
            lane_id: Some("lane-1"),
            target: "lane-1",
            cwd: &format!("{LANE}\\pkg"),
        },
        &lane_folder,
        WS,
    );
    assert_eq!(
        sc,
        Ok(BrokerScope {
            workspace: LANE.into(),
            worktree: None
        })
    );
    assert_eq!(lane_call(Some("lane-1"), &["status"], LANE, None), None);
    assert_eq!(
        lane_call(
            Some("lane-1"),
            &["add", "src\\a.ts"],
            &format!("{LANE}\\pkg"),
            None
        ),
        None
    );
    assert!(
        refused(&["add", &format!("{LANE}\\pkg\\src\\a.ts")])
            .unwrap()
            .contains("outside the workspace")
    );
}

#[test]
fn ts_git_broker_b_a_lane_that_sends_a_cwd_inside_the_main_workspace_outside_its_folder_is_refused()
{
    assert_eq!(
        lane_call(
            Some("lane-1"),
            &["reset", "--hard"],
            &format!("{WS}\\repo"),
            None
        )
        .unwrap(),
        format!("the working directory {WS}\\repo is outside this agent's folder {LANE}")
    );
    assert!(
        lane_call(Some("lane-1"), &["status"], WS, None)
            .unwrap()
            .contains("outside this agent's folder")
    );
    assert!(
        lane_call(
            Some("lane-1"),
            &["status"],
            &format!("{LANE}\\..\\..\\Users\\U\\ws"),
            None
        )
        .unwrap()
        .contains("outside this agent's folder")
    );
    assert!(
        lane_call(
            Some("lane-1"),
            &["add", &format!("{WS}\\repo\\x.ts")],
            LANE,
            None
        )
        .unwrap()
        .contains("outside the workspace")
    );
    assert!(
        lane_call(Some("lane-2"), &["clean", "-fd"], WS, None)
            .unwrap()
            .contains("outside this agent's folder")
    );
}

#[test]
fn ts_git_broker_a_lane_this_engine_does_not_run_gets_no_folder_the_main_session_keeps_the_main_workspace()
 {
    assert!(
        lane_call(Some("lane-9"), &["status"], LANE, None)
            .unwrap()
            .contains("agent \"lane-9\" is not running in this engine")
    );
    let sc = broker_scope(
        BrokerCall {
            lane_id: None,
            target: "master",
            cwd: &format!("{WS}\\repo"),
        },
        &lane_folder,
        WS,
    );
    assert_eq!(
        sc,
        Ok(BrokerScope {
            workspace: WS.into(),
            worktree: None
        })
    );
    assert_eq!(
        refused_git_call(&["push"], "why"),
        BrokerResult {
            code: 128,
            stdout: vec![],
            stderr: "lucid-git: refused: why\n".into(),
            refused: Some("why".into()),
            sub: "push".into()
        }
    );
}

#[test]
fn ts_git_broker_a_call_with_the_agent_token_that_names_a_running_lane_is_refused_never_run_in_the_main_workspace()
 {
    assert_eq!(
        lane_call(
            None,
            &["reset", "--hard"],
            &format!("{WS}\\repo"),
            Some("lane-2")
        )
        .unwrap(),
        "agent \"lane-2\" runs git over its own channel to LUCID; this call came without it, and LUCID does not run it in the main workspace"
    );
    assert!(
        lane_call(None, &["status"], LANE, Some("lane-1"))
            .unwrap()
            .contains("runs git over its own channel")
    );
    assert_eq!(
        lane_call(None, &["status"], &format!("{WS}\\repo"), Some("master")),
        None
    );
    assert_eq!(
        lane_call(None, &["status"], &format!("{WS}\\repo"), Some("unknown")),
        None
    );
}

// ---- P-SANDBOX.21 amendment 3 ----

const REPO: &str = "C:\\Users\\U\\repo";
const TOP: &str = "C:\\Users\\U\\repo.lucid-worktrees\\fix-a1b2c3";
const MADE: &str = "gitdir: C:/Users/U/repo/.git/worktrees/fix-a1b2c3\n";

struct Io {
    kinds: BTreeMap<String, PathKind>,
    gitfile: String,
}
impl RepoIo for Io {
    fn kind(&self, p: &str) -> Option<PathKind> {
        self.kinds.get(p).copied()
    }
    fn read(&self, p: &str) -> Option<String> {
        (p == format!("{TOP}\\.git")).then(|| self.gitfile.clone())
    }
}

fn real() -> BTreeMap<String, PathKind> {
    [
        (format!("{TOP}\\.git"), PathKind::File),
        (format!("{REPO}\\.git"), PathKind::Dir),
        (format!("{REPO}\\.git\\worktrees"), PathKind::Dir),
        (
            format!("{REPO}\\.git\\worktrees\\fix-a1b2c3"),
            PathKind::Dir,
        ),
    ]
    .into()
}
fn io(gitfile: &str) -> Io {
    Io {
        kinds: real(),
        gitfile: gitfile.into(),
    }
}
fn wt() -> EngineWorktree {
    worktree_record(REPO, TOP)
}
fn found(w: &EngineWorktree) -> FindRepo {
    FindRepo::Found(FoundRepo {
        top: TOP.into(),
        git_dir: w.git_dir.clone(),
        common_dir: w.common_dir.clone(),
    })
}

#[test]
fn ts_git_broker_the_recorded_worktrees_gitfile_is_accepted_and_git_runs_on_the_recorded_directories()
 {
    let w = wt();
    assert_eq!(
        w,
        EngineWorktree {
            top: TOP.into(),
            git_dir: format!("{REPO}\\.git\\worktrees\\fix-a1b2c3"),
            common_dir: format!("{REPO}\\.git")
        }
    );
    assert_eq!(
        find_repo(&format!("{TOP}\\src"), TOP, &io(MADE), Some(&w)),
        found(&w)
    );
    assert_eq!(
        find_repo(
            &format!("{TOP}\\pkg\\a"),
            &format!("{TOP}\\pkg"),
            &io(MADE),
            Some(&w)
        ),
        found(&w)
    );
    let env = broker_env(
        &BTreeMap::new(),
        BrokerEnvOpts {
            git_dir: Some(&w.git_dir),
            common_dir: Some(&w.common_dir),
            work_tree: Some(TOP),
            proxy_url: None,
        },
    );
    assert_eq!(
        [
            env["GIT_DIR"].as_str(),
            env["GIT_COMMON_DIR"].as_str(),
            env["GIT_WORK_TREE"].as_str()
        ],
        [w.git_dir.as_str(), w.common_dir.as_str(), TOP]
    );
}

#[test]
fn ts_git_broker_a_gitfile_the_lane_rewrote_to_point_anywhere_else_is_refused_and_never_followed() {
    let w = wt();
    for forged in [
        "gitdir: C:/Users/U/secret/.git\n",
        "gitdir: C:/Users/U/repo/.git\n",
        "gitdir: ../../repo/.git/worktrees/other\n",
    ] {
        match find_repo(TOP, TOP, &io(forged), Some(&w)) {
            FindRepo::Refuse(m) => assert!(m.contains(&format!("not to {}, the git directory of the worktree LUCID created for this agent; LUCID never follows a gitfile anywhere else", w.git_dir)), "{m}"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        find_repo(TOP, TOP, &io("ref: nothing"), Some(&w)),
        FindRepo::Refuse(format!("{TOP}\\.git does not name a git directory"))
    );
}

#[test]
fn ts_git_broker_a_gitfile_anywhere_but_the_recorded_worktree_or_with_no_record_is_refused_by_name_so_is_a_linked_repository_folder()
 {
    let w = wt();
    let other = "C:\\Users\\U\\repo.lucid-worktrees\\other-d4e5f6";
    struct OtherIo(String);
    impl RepoIo for OtherIo {
        fn kind(&self, p: &str) -> Option<PathKind> {
            (p == self.0).then_some(PathKind::File)
        }
        fn read(&self, _: &str) -> Option<String> {
            Some(MADE.into())
        }
    }
    match find_repo(other, other, &OtherIo(format!("{other}\\.git")), Some(&w)) {
        FindRepo::Refuse(m) => assert!(
            m.contains(&format!(
                "{other} is not the worktree LUCID created for this agent"
            )),
            "{m}"
        ),
        o => panic!("{o:?}"),
    }
    match find_repo(TOP, TOP, &io(MADE), None) {
        FindRepo::Refuse(m) => {
            assert!(m.contains("is a gitfile (a linked worktree or a submodule)"))
        }
        o => panic!("{o:?}"),
    }
    let mut linked = io(MADE);
    linked
        .kinds
        .insert(format!("{REPO}\\.git\\worktrees"), PathKind::Reparse);
    assert_eq!(
        find_repo(TOP, TOP, &linked, Some(&w)),
        FindRepo::Refuse(format!(
            "{REPO}\\.git\\worktrees is a link; LUCID runs git on this worktree only through real directories"
        ))
    );
    let mut pruned = io(MADE);
    pruned.kinds.remove(&w.git_dir);
    assert_eq!(
        find_repo(TOP, TOP, &pruned, Some(&w)),
        FindRepo::Refuse(format!(
            "{} is missing, so the worktree LUCID created for this agent is no longer registered in its repository",
            w.git_dir
        ))
    );
}

#[test]
fn ts_git_broker_a_held_lanes_record_from_disk_counts_only_when_it_is_one_the_engine_makes() {
    let w = wt();
    let j =
        |top: &str, g: &str, c: &str| serde_json::json!({"top": top, "gitDir": g, "commonDir": c});
    assert!(is_engine_worktree(&j(&w.top, &w.git_dir, &w.common_dir)));
    assert!(!is_engine_worktree(&j(
        &w.top,
        "C:\\Users\\U\\secret\\.git",
        &w.common_dir
    )));
    assert!(!is_engine_worktree(&j(
        &w.top,
        &w.git_dir,
        "C:\\Users\\U\\secret"
    )));
    assert!(!is_engine_worktree(&serde_json::Value::Null));
}

// ---- what holds the repo config ----

#[test]
fn ts_git_broker_config_writers_that_execute_nothing_run_unheld_everything_else_is_held() {
    let held = |argv: &[&str]| ok(argv).held;
    assert!(held(&["status"]));
    assert!(held(&["push", "origin"]));
    assert!(!held(&["config", "user.email", "a@b"]));
    assert!(!held(&["branch", "-d", "old"]));
    assert!(!held(&["remote", "add", "origin", "https://h/r"]));
    assert!(held(&["remote", "show", "origin"]));
    assert!(
        refused(&["remote", "add", "-f", "o", "https://h/r"])
            .unwrap()
            .contains("remote add -f")
    );
    assert!(
        refused(&["config", "--global", "user.name", "x"])
            .unwrap()
            .contains("--global")
    );
    assert!(refused(&["config", "--file=C:\\x", "a.b", "c"]).is_some());
}

// ---- tracking ----

#[test]
fn ts_git_broker_push_u_is_stripped_and_needs_its_remote_named() {
    let p = ok(&["push", "-u", "origin", "feature"]);
    assert_eq!(p.args, s(&["origin", "feature"]));
    assert_eq!(
        p.push_upstream,
        Some(PushUpstream {
            remote: "origin".into(),
            refs: s(&["feature"])
        })
    );
    assert!(refused(&["push", "-u"]).unwrap().contains("remote named"));
    assert!(
        refused(&["push", "-fu", "origin"])
            .unwrap()
            .contains("on its own")
    );
}

#[test]
fn ts_git_broker_push_upstream_calls_maps_head_src_dst_forced_and_full_refs_to_the_local_branch() {
    let up = |refs: &[&str]| PushUpstream {
        remote: "origin".into(),
        refs: s(refs),
    };
    let call = |a: &str, b: &str| s(&["branch", &format!("--set-upstream-to={a}"), b]);
    assert_eq!(
        push_upstream_calls(&up(&[]), Some("feat")),
        vec![call("origin/feat", "feat")]
    );
    assert_eq!(
        push_upstream_calls(
            &up(&["HEAD", "+a:b", "refs/heads/c", ":gone"]),
            Some("feat")
        ),
        vec![
            call("origin/feat", "feat"),
            call("origin/b", "a"),
            call("origin/c", "c")
        ]
    );
}

#[test]
fn ts_git_broker_checkout_switch_create_track_and_a_bare_name_are_recognized_track_is_rewritten_to_a_create()
 {
    let t = ok(&["checkout", "-b", "x", "origin/x"]).track.unwrap();
    assert_eq!(
        (t.branch.as_deref(), t.start.as_deref(), t.explicit),
        (Some("x"), Some("origin/x"), false)
    );
    let r = ok(&["checkout", "--track", "origin/foo"]);
    assert_eq!(r.args, s(&["-b", "foo", "origin/foo"]));
    let t = r.track.unwrap();
    assert_eq!((t.branch.as_deref(), t.explicit), (Some("foo"), true));
    let t = ok(&["switch", "feature"]).track.unwrap();
    assert_eq!((t.guess.as_deref(), t.branch), (Some("feature"), None));
    assert!(
        ok(&["switch", "-c", "y", "--no-track", "origin/y"])
            .track
            .unwrap()
            .none
    );
}

// ---- repo config allowlist ----

#[test]
fn ts_git_broker_a_freshly_cloned_repos_config_is_allowed() {
    assert_eq!(
        refused_config_key(&[
            "core.repositoryformatversion",
            "core.filemode",
            "core.bare",
            "core.logallrefupdates",
            "core.symlinks",
            "core.ignorecase",
            "remote.origin.url",
            "remote.origin.fetch",
            "branch.master.remote",
            "branch.master.merge",
            "remote.my.fork.url"
        ]),
        None
    );
}

macro_rules! key_rows {
    ($($name:ident => $key:expr),* $(,)?) => { $(
        #[test]
        fn $name() { assert_eq!(refused_config_key(&["core.bare", $key]), Some($key)); }
    )* };
}
key_rows! {
    ts_git_broker_core_fsmonitor_is_refused => "core.fsmonitor",
    ts_git_broker_core_hooks_path_is_refused => "core.hooksPath",
    ts_git_broker_core_pager_is_refused => "core.pager",
    ts_git_broker_core_editor_is_refused => "core.editor",
    ts_git_broker_core_ssh_command_is_refused => "core.sshCommand",
    ts_git_broker_credential_helper_is_refused => "credential.helper",
    ts_git_broker_credential_https_h_helper_is_refused => "credential.https://h.helper",
    ts_git_broker_filter_lfs_clean_is_refused => "filter.lfs.clean",
    ts_git_broker_diff_x_textconv_is_refused => "diff.x.textconv",
    ts_git_broker_diff_external_is_refused => "diff.external",
    ts_git_broker_merge_x_driver_is_refused => "merge.x.driver",
    ts_git_broker_include_path_is_refused => "include.path",
    ts_git_broker_include_if_gitdir_x_path_is_refused => "includeIf.gitdir:x.path",
    ts_git_broker_alias_st_is_refused => "alias.st",
    ts_git_broker_remote_origin_uploadpack_is_refused => "remote.origin.uploadpack",
    ts_git_broker_core_worktree_is_refused => "core.worktree",
    ts_git_broker_extensions_worktreeconfig_is_refused => "extensions.worktreeconfig",
    ts_git_broker_lfs_customtransfer_x_path_is_refused => "lfs.customtransfer.x.path",
    ts_git_broker_submodule_x_update_is_refused => "submodule.x.update",
    ts_git_broker_http_proxy_is_refused => "http.proxy",
}

// ---- forced overrides and environment ----

#[test]
fn ts_git_broker_every_call_turns_hooks_and_fsmonitor_off_allows_only_https_and_never_recurses_into_submodules()
 {
    let c = forced_config("C:\\t\\nohooks", None).join(" ");
    for want in [
        "core.hooksPath=C:\\t\\nohooks",
        "core.fsmonitor=false",
        "protocol.allow=never",
        "protocol.https.allow=always",
        "submodule.recurse=false",
        "gc.autoDetach=false",
    ] {
        assert!(c.contains(want), "{want}");
    }
    assert!(
        forced_config("h", Some("http://127.0.0.1:9"))
            .join(" ")
            .contains("http.proxy=http://127.0.0.1:9")
    );
}

#[test]
fn ts_git_broker_the_engines_git_and_proxy_variables_never_reach_host_git_editors_are_no_ops() {
    let base: BTreeMap<String, String> = [
        ("Path", "C:\\x"),
        ("GIT_DIR", "C:\\evil"),
        ("git_config_parameters", "'core.fsmonitor=calc'"),
        ("HTTPS_PROXY", "http://evil"),
        ("NO_PROXY", "*"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    let env = broker_env(
        &base,
        BrokerEnvOpts {
            git_dir: Some(&format!("{WS}\\.git")),
            work_tree: Some(WS),
            ..Default::default()
        },
    );
    assert_eq!(env["GIT_DIR"], format!("{WS}\\.git"));
    assert_eq!(env["GIT_COMMON_DIR"], format!("{WS}\\.git"));
    let re = regex::Regex::new("(?i)config_parameters|https_proxy|no_proxy").unwrap();
    assert!(!env.keys().any(|k| re.is_match(k)));
    assert_eq!(env["GIT_EDITOR"], ":");
    assert_eq!(env["Path"], "C:\\x");
}

// ---- findRepo ----

struct Kinds(BTreeMap<String, PathKind>);
impl RepoIo for Kinds {
    fn kind(&self, p: &str) -> Option<PathKind> {
        self.0.get(p).copied()
    }
}
fn kinds(rows: &[(&str, PathKind)]) -> Kinds {
    Kinds(rows.iter().map(|(p, k)| (p.to_string(), *k)).collect())
}

#[test]
fn ts_git_broker_walks_up_to_the_repo_but_never_above_the_workspace() {
    let git = format!("{WS}\\.git");
    assert_eq!(
        find_repo(
            &format!("{WS}\\src\\a"),
            WS,
            &kinds(&[(&git, PathKind::Dir)]),
            None
        ),
        FindRepo::Found(FoundRepo {
            top: WS.into(),
            git_dir: git.clone(),
            common_dir: git
        })
    );
    assert_eq!(
        find_repo(
            &format!("{WS}\\src"),
            WS,
            &kinds(&[("C:\\Users\\U\\.git", PathKind::Dir)]),
            None
        ),
        FindRepo::NotFound
    );
}

#[test]
fn ts_git_broker_a_gitfile_a_linked_git_or_a_commondir_redirect_is_refused() {
    let git = format!("{WS}\\.git");
    assert!(matches!(
        find_repo(WS, WS, &kinds(&[(&git, PathKind::File)]), None),
        FindRepo::Refuse(_)
    ));
    assert!(matches!(
        find_repo(WS, WS, &kinds(&[(&git, PathKind::Reparse)]), None),
        FindRepo::Refuse(_)
    ));
    assert!(matches!(
        find_repo(
            WS,
            WS,
            &kinds(&[
                (&git, PathKind::Dir),
                (&format!("{git}\\commondir"), PathKind::File)
            ]),
            None
        ),
        FindRepo::Refuse(_)
    ));
}

// ---- characterization ----

#[test]
fn char_git_broker_subcommand_table_and_version_alias() {
    assert_eq!(BROKERED_SUBCOMMANDS.len(), 55);
    assert_eq!(BROKERED_SUBCOMMANDS[0], "add");
    let r = refused(&["nope"]).unwrap();
    assert!(r.starts_with("`nope` is not one of the git subcommands LUCID runs outside the sandbox (aliases and external git-* commands never run). Allowed: add, apply,"));
    assert!(r.ends_with(", whatchanged"));
    assert_eq!(refused(&[]).unwrap(), "usage: git <subcommand> [<args>]");
    let v = ok(&["--version"]);
    assert_eq!(
        (v.sub.as_str(), v.repo, v.held, v.network),
        ("version", SubRepo::None, false, false)
    );
    assert!(
        refused(&["--version", "x"])
            .unwrap()
            .contains("global options (--version)")
    );
}

#[test]
fn char_git_broker_plan_flags_by_subcommand() {
    let p = ok(&["fetch", "origin"]);
    assert_eq!((p.network, p.held, p.repo), (true, true, SubRepo::Required));
    let p = ok(&["diff"]);
    assert_eq!(p.repo, SubRepo::Optional);
    let p = ok(&["clone", "https://h/r"]);
    assert_eq!((p.network, p.held, p.repo), (true, false, SubRepo::None));
    assert!(ok(&["remote", "prune", "origin"]).network);
    assert!(!ok(&["remote"]).held);
    assert!(!ok(&["remote", "get-url", "origin"]).held);
    assert!(
        refused(&["remote", "frobnicate"])
            .unwrap()
            .contains("`remote frobnicate` is not supported")
    );
    assert!(
        refused(&["fetch", "--set-upstream"])
            .unwrap()
            .contains("fetch --set-upstream")
    );
    assert!(
        refused(&["pull", "--set-upstream"])
            .unwrap()
            .contains("pull --set-upstream")
    );
    assert!(refused(&["config", "-e"]).unwrap().contains("`config -e`"));
}

#[test]
fn char_git_broker_text_options_are_not_paths_and_double_dash_is_skipped() {
    assert!(plan(&["log", "--grep", "C:\\outside", "--author=D:\\x"]).is_ok());
    assert!(plan(&["commit", "-m", "..\\..\\x"]).is_ok());
    assert!(plan(&["commit", "-qam", "C:\\x\\y"]).is_ok()); // -[a-z]*m consumes the next argument
    assert!(plan(&["log", "--format=%H", "-S", "D:\\z"]).is_ok());
    assert!(refused(&["log", "--", "..\\x"]).is_some());
    let p = ok(&["add", "a/b", "c\\d"]);
    assert_eq!(p.paths, vec![format!("{WS}\\a\\b"), format!("{WS}\\c\\d")]);
}

#[test]
fn char_git_broker_arg_path_cases() {
    let c = "C:\\Users\\U\\ws";
    assert_eq!(arg_path("", c), None);
    assert_eq!(arg_path("https://h/r", c), None);
    assert_eq!(arg_path("HEAD", c), None);
    assert_eq!(arg_path("main", c), None);
    assert_eq!(
        arg_path("a/b", c).as_deref(),
        Some("C:\\Users\\U\\ws\\a\\b")
    );
    assert_eq!(arg_path("..", c).as_deref(), Some("C:\\Users\\U"));
    assert_eq!(arg_path("..x", c).as_deref(), Some("C:\\Users\\U\\ws\\..x"));
    assert_eq!(
        arg_path("\\\\srv\\share\\f", c).as_deref(),
        Some("\\\\srv\\share\\f")
    );
    assert_eq!(arg_path("//srv/share", c).as_deref(), Some("//srv/share"));
    assert_eq!(arg_path("D:\\x\\..\\y", c).as_deref(), Some("D:\\y"));
    assert_eq!(arg_path("D:x", c).as_deref(), Some("D:x"));
    assert_eq!(arg_path("c:x", c).as_deref(), Some("C:\\Users\\U\\ws\\x"));
    assert_eq!(arg_path(":/src", c), None); // magic stripped, leaving a bare name
    assert_eq!(
        arg_path(":(glob)x/y", c).as_deref(),
        Some("C:\\Users\\U\\ws\\x\\y")
    );
    assert_eq!(arg_path(":!foo", c), None);
    assert_eq!(arg_path("/abs", c).as_deref(), Some("C:\\abs"));
}

#[test]
fn char_git_broker_a_drive_relative_path_is_never_inside() {
    assert!(
        refused(&["add", "D:x"])
            .unwrap()
            .contains("outside the workspace")
    );
}

#[test]
fn char_git_broker_dash_u_variants_and_push_option_values() {
    assert!(
        refused(&["push", "--set-upstream"])
            .unwrap()
            .contains("remote named")
    );
    let p = ok(&[
        "push",
        "--set-upstream",
        "-o",
        "ci.skip",
        "origin",
        "feat:dev",
    ]);
    assert_eq!(p.args, s(&["-o", "ci.skip", "origin", "feat:dev"]));
    assert_eq!(
        p.push_upstream.unwrap(),
        PushUpstream {
            remote: "origin".into(),
            refs: s(&["feat:dev"])
        }
    );
    // quirk: a one-letter `a:b` refspec reads as a drive-relative path
    assert!(
        refused(&["push", "--set-upstream", "origin", "a:b"])
            .unwrap()
            .contains("outside the workspace")
    );
    assert!(plan(&["push", "-ou", "origin"]).is_ok()); // `-o` cluster is not tracking
    assert!(ok(&["push", "-ou", "origin"]).push_upstream.is_none());
}

#[test]
fn char_git_broker_switch_and_checkout_variants() {
    let t = ok(&["switch", "-c", "n"]).track.unwrap();
    assert_eq!((t.branch.as_deref(), t.start), (Some("n"), None));
    let r = ok(&["switch", "--track", "origin/foo"]);
    assert_eq!(r.args, s(&["-c", "foo", "origin/foo"]));
    // quirk: the start point is also path-like, so it lands in `paths`
    assert_eq!(
        r_paths(&["switch", "--track", "origin/foo"]),
        vec![format!("{WS}\\origin\\foo")]
    );
    let r = ok(&["checkout", "-t", "refs/remotes/up/dev"]);
    assert_eq!(r.args, s(&["-b", "dev", "refs/remotes/up/dev"]));
    assert_eq!(
        refused(&["checkout", "--track"]).unwrap(),
        "`checkout --track` needs a start point"
    );
    let t = ok(&["checkout", "--", "file"]).track.unwrap();
    assert_eq!(t.guess, None);
    let t = ok(&["checkout", "a", "b"]).track.unwrap();
    assert_eq!(t.guess, None);
    assert!(
        ok(&["checkout", "--no-track", "-b", "q"])
            .track
            .unwrap()
            .none
    );
}

#[test]
fn char_git_broker_push_upstream_calls_edge_cases() {
    let up = |refs: &[&str]| PushUpstream {
        remote: "o".into(),
        refs: s(refs),
    };
    assert!(push_upstream_calls(&up(&[]), None).is_empty());
    assert!(push_upstream_calls(&up(&["HEAD"]), None).is_empty());
    assert!(push_upstream_calls(&up(&["x:"]), Some("c")).is_empty());
    assert_eq!(
        push_upstream_calls(&up(&["a:b:c"]), Some("c")),
        vec![s(&["branch", "--set-upstream-to=o/b", "a"])]
    );
    assert_eq!(
        push_upstream_calls(&up(&["refs/heads/a:refs/heads/b"]), None),
        vec![s(&["branch", "--set-upstream-to=o/b", "a"])]
    );
}

#[test]
fn char_git_broker_forced_config_shape_and_env_rules() {
    let c = forced_config("H", None);
    assert_eq!(c.last().unwrap(), "--no-pager");
    assert_eq!(&c[..2], ["-c", "core.hooksPath=H"]);
    assert_eq!(c.len(), 2 * 11 + 1);
    assert_eq!(forced_config("H", Some("p")).len(), 2 * 12 + 1);
    let base: BTreeMap<String, String> = [
        ("A", "1"),
        ("http_proxy", "x"),
        ("ALL_PROXY", "x"),
        ("gitx", "keep"),
        ("GITHUB_TOKEN", "kept"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .into();
    let env = broker_env(
        &base,
        BrokerEnvOpts {
            proxy_url: Some("http://p"),
            ..Default::default()
        },
    );
    assert_eq!(env.get("A").map(String::as_str), Some("1"));
    assert!(!env.contains_key("http_proxy") && !env.contains_key("ALL_PROXY"));
    assert_eq!(env.get("gitx").map(String::as_str), Some("keep")); // /^GIT_/ needs the underscore
    assert!(env.contains_key("GITHUB_TOKEN"));
    assert_eq!(
        (
            env["HTTPS_PROXY"].as_str(),
            env["NO_PROXY"].as_str(),
            env["GIT_TERMINAL_PROMPT"].as_str(),
            env["PAGER"].as_str()
        ),
        ("http://p", "", "0", "cat")
    );
    assert!(!env.contains_key("GIT_DIR")); // needs both gitDir and workTree
    let e2 = broker_env(
        &BTreeMap::new(),
        BrokerEnvOpts {
            git_dir: Some("G"),
            work_tree: None,
            ..Default::default()
        },
    );
    assert!(!e2.contains_key("GIT_DIR"));
    let e3 = broker_env(
        &BTreeMap::new(),
        BrokerEnvOpts {
            git_dir: Some("G"),
            common_dir: Some("C"),
            work_tree: Some("W"),
            proxy_url: None,
        },
    );
    assert_eq!(
        (e3["GIT_DIR"].as_str(), e3["GIT_COMMON_DIR"].as_str()),
        ("G", "C")
    );
}

#[test]
fn char_git_broker_a_ref_storage_value_is_one_of_gits_two_formats() {
    for (value, refused) in [
        (Some("files"), false),
        (Some("reftable"), false),
        (Some("files:///elsewhere/.git"), true),
        (Some("Files"), true),
        (Some(""), true),
        (None, true),
    ] {
        assert_eq!(
            refused_config_value("extensions.refStorage", value),
            refused,
            "{value:?}"
        );
    }
    assert!(!refused_config_value("core.bare", Some("anything")));
}

#[test]
fn char_git_broker_a_key_is_named_without_its_subsection() {
    for (key, label) in [
        (
            "credential.https://u:p@h.example.helper",
            "credential.<...>.helper",
        ),
        ("filter.x.clean", "filter.<...>.clean"),
        ("alias.st", "alias.st"),
        ("include", "include"),
        ("a..b", "a.<...>.b"),
    ] {
        assert_eq!(key_label(key), label);
    }
}

#[test]
fn ts_host_git_sites_agent_git_refusals_name_the_subcommand_or_the_option_never_its_value() {
    for argv in [
        &["--config-env=http.extraHeader=tok-1", "status"][..],
        &["-chttp.extraHeader=tok-1", "status"],
        &["rebase", "-xecho tok-1"],
        &["nope tok-1"],
    ] {
        let why = plan_git_call(argv, "C:\\w", "C:\\w").unwrap_err();
        let result = refused_git_call(argv, &why);
        assert!(!format!("{why}{}", result.sub).contains("tok-1"), "{why}");
    }
}

#[test]
fn char_git_broker_refused_config_key_is_case_insensitive_and_returns_the_first_offender() {
    assert_eq!(refused_config_key(&["CORE.FileMode", "USER.Name"]), None);
    assert_eq!(
        refused_config_key(&["core.bare", "b.bad", "a.bad"]),
        Some("b.bad")
    );
    assert_eq!(refused_config_key(&[]), None);
    assert_eq!(refused_config_key(&["core.bareX"]), Some("core.bareX")); // anchored
    assert_eq!(
        refused_config_key(&["color.ui", "color.diff.new", "color.a.b.c"]),
        Some("color.a.b.c")
    );
    assert_eq!(
        refused_config_key(&["remote.a.b.url", "branch.x/y.merge", "lfs.a.b.access"]),
        None
    );
}

#[test]
fn char_git_broker_worktree_record_and_validation() {
    let w = worktree_record("C:\\r\\", "C:\\r.lucid-worktrees\\a\\..\\s1\\");
    assert_eq!(
        w,
        EngineWorktree {
            top: "C:\\r.lucid-worktrees\\s1\\".into(),
            git_dir: "C:\\r\\.git\\worktrees\\s1".into(),
            common_dir: "C:\\r\\.git".into()
        }
    );
    let j = |v: serde_json::Value| is_engine_worktree(&v);
    assert!(!j(serde_json::json!("str")));
    assert!(!j(
        serde_json::json!({"top": "rel", "gitDir": "x", "commonDir": "y\\.git"})
    ));
    assert!(!j(
        serde_json::json!({"top": "C:\\t", "gitDir": 1, "commonDir": "C:\\r\\.git"})
    ));
    assert!(!j(
        serde_json::json!({"top": "C:\\t\\s", "gitDir": "C:\\r\\.git\\worktrees\\s", "commonDir": "C:\\r\\notgit"})
    ));
    // win32 comparisons are case-insensitive
    assert!(j(
        serde_json::json!({"top": "C:\\t\\s", "gitDir": "C:\\R\\.GIT\\worktrees\\s", "commonDir": "C:\\r\\.GIT"})
    ));
    assert!(j(
        serde_json::json!({"top": "C:\\t\\s", "gitDir": "C:\\r\\.git\\worktrees\\s", "commonDir": "C:\\r\\.git"})
    ));
}

#[test]
fn char_git_broker_find_repo_walk_and_worktree_fallback() {
    // no .git anywhere, no worktree: not found
    assert_eq!(
        find_repo(&format!("{WS}\\a"), WS, &kinds(&[]), None),
        FindRepo::NotFound
    );
    // the workspace lies inside the worktree: the worktree top is checked after the walk
    let w = wt();
    let inner = format!("{TOP}\\pkg");
    assert_eq!(find_repo(&inner, &inner, &io(MADE), Some(&w)), found(&w));
    // worktree top == workspace: no fallback
    assert_eq!(
        find_repo(TOP, TOP, &kinds(&[]), Some(&w)),
        FindRepo::NotFound
    );
    // a non-file .git at the worktree top is refused by name
    let dir_top = Io {
        kinds: [(format!("{TOP}\\.git"), PathKind::Dir)].into(),
        gitfile: String::new(),
    };
    let r = find_repo(&inner, &inner, &dir_top, Some(&w));
    assert!(matches!(r, FindRepo::Refuse(_)), "{r:?}");
    // reparse refusal text
    let g = format!("{WS}\\.git");
    assert_eq!(
        find_repo(WS, WS, &kinds(&[(&g, PathKind::Reparse)]), None),
        FindRepo::Refuse(format!(
            "{g} is a link; LUCID runs git only on a real .git directory"
        ))
    );
    assert_eq!(
        find_repo(
            WS,
            WS,
            &kinds(&[
                (&g, PathKind::Dir),
                (&format!("{g}\\commondir"), PathKind::Dir)
            ]),
            None
        ),
        FindRepo::Refuse(format!(
            "{g}\\commondir redirects git elsewhere; LUCID refuses it"
        ))
    );
}

#[test]
fn char_git_broker_broker_scope_normalizes_cwd_and_checks_empty_target() {
    let sc = broker_scope(
        BrokerCall {
            lane_id: Some("lane-1"),
            target: "x",
            cwd: "pkg\\a",
        },
        &lane_folder,
        WS,
    );
    assert_eq!(sc.unwrap().workspace, LANE);
    assert!(
        broker_scope(
            BrokerCall {
                lane_id: Some("lane-1"),
                target: "x",
                cwd: "..\\x"
            },
            &lane_folder,
            WS
        )
        .is_err()
    );
    assert!(
        broker_scope(
            BrokerCall {
                lane_id: None,
                target: "",
                cwd: "C:\\x"
            },
            &lane_folder,
            WS
        )
        .is_ok()
    );
}

#[test]
fn char_git_broker_refused_git_call_sub_is_first_arg_or_empty() {
    assert_eq!(refused_git_call(&[], "w").sub, "");
    assert_eq!(refused_git_call(&["a", "b"], "w").sub, "a");
}

fn r_paths(argv: &[&str]) -> Vec<String> {
    ok(argv).paths
}

#[test]
fn char_git_broker_only_the_listed_subcommands_are_taken() {
    for name in ["no-such-command", "statuses", "STATUS"] {
        let e = plan(&[name]).unwrap_err();
        assert!(
            e.contains("is not one of the git subcommands"),
            "{name}: {e}"
        );
    }
}

// ---- characterization: win32 device-path prefixes never escape the workspace via `..` ----

#[test]
fn char_git_broker_device_paths_with_dotdot_are_outside_the_workspace() {
    for p in [r"\\?\C:\ws\..\..\x", r"\\.\C:\ws\..\..\x"] {
        assert_eq!(arg_path(p, r"C:\ws").as_deref(), Some(p), "{p}");
        let r = plan_in(&["add", p], r"C:\ws");
        assert_eq!(
            r.unwrap_err(),
            format!("{p} is outside the workspace, and git here runs with your full file access")
        );
    }
}
