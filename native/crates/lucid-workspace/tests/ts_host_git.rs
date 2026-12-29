// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/host_git.test.ts, with `char_` tests of what it leaves open. A real git runs on
// real repositories.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;
mod host_git_world;

use std::fs;
use std::path::Path;

use common::Tmp;
use host_git_world::*;
use lucid_workspace::host_git::*;

#[cfg(unix)]
use std::sync::atomic::Ordering;

const PLAIN: Hooks = Hooks::Off;
const HOOKS: Hooks = Hooks::Repository;

fn run(h: &HostGit, dir: &Path, args: &[&str]) -> HostGitResult {
    h.run(dir, args, &HostGitOptions::default())
}

#[cfg(unix)]
fn commit(h: &HostGit, dir: &Path, o: &HostGitOptions<'_>) -> HostGitResult {
    h.run(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "x",
        ],
        o,
    )
}

#[cfg(unix)]
fn with_hooks() -> HostGitOptions<'static> {
    HostGitOptions {
        hooks: HOOKS,
        ..HostGitOptions::default()
    }
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_repository_hook_gets_no_provider_key_and_no_lucid_token_path_home_other_variables_and_the_callers_env_still_reach_it()
 {
    let t = Tmp::new("hg-env");
    let d = repo(t.path(), "repo");
    let dump = t.path().join("hook-env.txt");
    script(
        &d.join(".git/hooks/pre-commit"),
        &format!("env > \"{}\"", slashed(&dump)),
    );
    let mut h = host(t.path());
    for (k, v) in [
        ("HOSTGIT_TEST_PROVIDER", "provider-secret-1"),
        ("HOSTGIT_TEST_API_KEY", "shape-secret-2"),
        ("LUCID_HOSTGIT_TEST_TOKEN", "lucid-secret-3"),
        ("HOSTGIT_TEST_KEEP", "kept-4"),
    ] {
        h.env.insert(k.into(), v.into());
    }
    h.provider_names = Ok(vec!["HOSTGIT_TEST_PROVIDER".into()]);
    let r = commit(
        &h,
        &d,
        &HostGitOptions {
            env: &[("HOSTGIT_TEST_CALLER", "caller-5")],
            ..with_hooks()
        },
    );
    assert_eq!(r.refused, None);
    assert!(r.ok, "{}", r.err);
    let env = fs::read_to_string(&dump).expect("the hook ran");
    for secret in ["provider-secret-1", "shape-secret-2", "lucid-secret-3"] {
        assert!(!env.contains(secret), "{secret} reached the hook");
    }
    assert!(env.contains("HOSTGIT_TEST_KEEP=kept-4"));
    assert!(env.contains("HOSTGIT_TEST_CALLER=caller-5"));
    assert!(env.lines().any(|l| l.starts_with("PATH=") && l.len() > 5));
    assert!(env.lines().any(|l| l.starts_with("HOME=") && l.len() > 5));
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_repository_hookspath_refuses_a_repo_hooks_call_with_the_key_named_and_nothing_runs()
 {
    let t = Tmp::new("hg-hp");
    let d = repo(t.path(), "repo");
    git(&d, &["config", "core.hooksPath", ".githooks"]);
    let marker = t.path().join("ran");
    script(
        &d.join(".githooks/pre-commit"),
        &format!("echo ran > \"{}\"", slashed(&marker)),
    );
    let h = host(t.path());
    let r = commit(&h, &d, &with_hooks());
    assert!(!r.ok);
    assert!(
        r.refused
            .as_deref()
            .is_some_and(|w| w.contains("\"core.hookspath\"")),
        "{:?}",
        r.refused
    );
    assert!(!marker.exists());
    let status = run(&h, &d, &["status", "--porcelain"]);
    assert_eq!(status.refused, None);
    assert!(status.ok, "{}", status.err);
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_repo_hooks_call_does_not_hold_the_config_a_hook_can_write_it_and_the_commit_goes_through()
 {
    let t = Tmp::new("hg-cfg");
    let d = repo(t.path(), "repo");
    script(
        &d.join(".git/hooks/pre-commit"),
        "git config --local core.abbrev 9 || exit 7",
    );
    let r = commit(&host(t.path()), &d, &with_hooks());
    assert_eq!(r.refused, None);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(git(&d, &["config", "--local", "core.abbrev"]), "9");
}

#[test]
fn ts_host_git_provider_names_that_cannot_be_read_refuse_the_call_before_git_runs() {
    let t = Tmp::new("hg-names");
    let mut h = host(t.path());
    h.provider_names = Err("settings unreadable".into());
    // A git that does not exist: it is never started.
    h.git = t.path().join("no-git");
    let r = run(&h, t.path(), &["status"]);
    assert!(!r.ok);
    assert!(
        r.refused
            .as_deref()
            .is_some_and(|w| w.contains("settings unreadable"))
    );
    let own = h.own_git(t.path(), &["status"], &OwnGitOptions::default());
    assert_eq!(own.refused, r.refused);
    assert_eq!(h.repo_paths(t.path(), HOST_GIT_TIMEOUT).err(), r.refused);
}

#[test]
fn ts_host_git_overridden_and_inert_keys_pass_core_hookspath_passes_only_when_no_repository_hook_runs()
 {
    let ok = [
        "core.repositoryformatversion",
        "core.fsmonitor",
        "core.hookspath",
        "branch.main.vscode-merge-base",
        "branch.feat/x.github-pr-owner-number",
        "remote.origin.gh-resolved",
        "remote.origin.url",
        "submodule.lib.url",
        "submodule.lib.active",
        "submodule.active",
        "submodule.recurse",
        "diff.ignoresubmodules",
    ];
    assert_eq!(host_refused_config_key(&ok, PLAIN), None);
    assert_eq!(host_refused_config_key(&ok, HOOKS), Some("core.hookspath"));
    let without: Vec<&str> = ok.into_iter().filter(|k| *k != "core.hookspath").collect();
    assert_eq!(host_refused_config_key(&without, HOOKS), None);
}

#[test]
fn ts_host_git_everyday_settings_that_start_nothing_pass_in_both_modes() {
    let ok = [
        "blame.ignorerevsfile",
        "gitflow.branch.master",
        "gitflow.prefix.feature",
        "http.postbuffer",
        "core.excludesfile",
        "core.compression",
        "pack.threads",
        "merge.renamelimit",
        "push.gpgsign",
        "difftool.prompt",
        "remote.origin.lfsurl",
        "branch.feat/x.gh-merge-base",
        "core.editor",
        "core.worktree",
        "extensions.worktreeconfig",
    ];
    for hooks in [PLAIN, HOOKS] {
        assert_eq!(host_refused_config_key(&ok, hooks), None);
    }
}

#[test]
fn ts_host_git_every_exec_capable_key_is_refused_in_both_modes() {
    for key in [
        "filter.lfs.smudge",
        "filter.x.process",
        "diff.x.textconv",
        "diff.x.command",
        "diff.external",
        "merge.x.driver",
        "include.path",
        "includeif.gitdir:~/x.path",
        "core.sshcommand",
        "core.pager",
        "core.askpass",
        "sequence.editor",
        "pager.log",
        "credential.helper",
        "credential.https://h.helper",
        "submodule.lib.update",
        "gpg.program",
        "gpg.format",
        "alias.st",
        "alias.lfs",
        "gpg.ssh.defaultkeycommand",
        "difftool.x.cmd",
        "http.proxy",
        "gitflow",
        "protocol.ext.allow",
        "core.gitproxy",
        "remote.origin.uploadpack",
    ] {
        for hooks in [PLAIN, HOOKS] {
            assert_eq!(host_refused_config_key(&[key], hooks), Some(key));
        }
    }
}

#[cfg(unix)]
#[test]
fn ts_host_git_an_editor_starts_nothing() {
    let t = Tmp::new("hg-editor");
    let d = repo(t.path(), "r");
    let marker = t.path().join("ran");
    git(
        &d,
        &[
            "config",
            "core.editor",
            &format!("touch \"{}\" #", slashed(&marker)),
        ],
    );
    let h = host(t.path());
    for r in [
        run(&h, &d, &["log", "-1"]),
        run(&h, &d, &["status"]),
        h.run(
            &d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-e",
                "-m",
                "x",
            ],
            &with_hooks(),
        ),
    ] {
        assert!(r.ok && r.refused.is_none(), "{}", r.err);
    }
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn ts_host_git_an_alias_named_like_the_users_login_helper_the_call_is_refused_with_the_key_named() {
    let t = Tmp::new("hg-helper");
    let d = repo(t.path(), "r");
    let id = commit_file(&d);
    let marker = t.path().join("ran");
    let global = t.path().join("global");
    fs::write(&global, "[credential]\n\thelper = not-installed\n").expect("written");
    let (url, _) = answering("401 Unauthorized");
    lack(&d, &url, &id);
    git(
        &d,
        &[
            "config",
            "alias.credential-not-installed",
            &format!("!touch \"{}\"", slashed(&marker)),
        ],
    );
    let r = host(t.path()).run(
        &d,
        &["-c", "protocol.http.allow=always", "cat-file", "-p", &id],
        &HostGitOptions {
            lazy_fetch: true,
            env: &[("GIT_CONFIG_GLOBAL", &slashed(&global))],
            ..HostGitOptions::default()
        },
    );
    assert!(!marker.exists());
    assert!(!r.ok);
    assert_eq!(
        r.refused_key.as_deref(),
        Some("alias.credential-not-installed")
    );
}

#[cfg(unix)]
#[test]
fn ts_host_git_an_alias_named_like_a_command_in_the_users_filter_the_call_is_refused_with_the_key_named()
 {
    let t = Tmp::new("hg-filter");
    let d = repo(t.path(), "r");
    fs::write(d.join(".gitattributes"), "*.txt filter=big\n").expect("written");
    commit_file(&d);
    let marker = t.path().join("ran");
    let global = t.path().join("global");
    fs::write(
        &global,
        "[filter \"big\"]\n\tclean = git not-installed clean -- %f\n",
    )
    .expect("written");
    git(
        &d,
        &[
            "config",
            "alias.not-installed",
            &format!("!touch \"{}\"; cat #", slashed(&marker)),
        ],
    );
    fs::write(d.join("a.txt"), "b\n").expect("written");
    let r = host(t.path()).run(
        &d,
        &["diff", "HEAD"],
        &HostGitOptions {
            env: &[("GIT_CONFIG_GLOBAL", &slashed(&global))],
            ..HostGitOptions::default()
        },
    );
    assert!(!marker.exists());
    assert!(!r.ok);
    assert_eq!(r.refused_key.as_deref(), Some("alias.not-installed"));
}

#[test]
fn ts_host_git_core_worktree_a_submodule_is_read_a_work_tree_that_is_not_the_repositorys_own_folder_is_refused()
 {
    let t = Tmp::new("hg-wt");
    let lib = repo(t.path(), "lib");
    let outer = repo(t.path(), "outer");
    git(&outer, &["submodule", "add", "-q", &slashed(&lib), "sub"]);
    let h = host(t.path());
    let sub = h.run(
        &outer.join("sub"),
        &["log", "--format=%s"],
        &HostGitOptions {
            top: true,
            ..HostGitOptions::default()
        },
    );
    assert_eq!(sub.out.trim(), "one", "{}", sub.err);
    let d = repo(&t.path().join("home"), "r");
    git(
        &d,
        &["config", "core.worktree", &slashed(&t.path().join("home"))],
    );
    let r = run(&h, &d, &["status"]);
    assert!(!r.ok);
    assert_eq!(r.refused_key.as_deref(), Some("core.worktree"));
}

#[test]
fn ts_host_git_extensions_worktreeconfig_the_work_trees_own_settings_are_checked_too() {
    let t = Tmp::new("hg-tree");
    let d = repo(t.path(), "r");
    git(&d, &["config", "extensions.worktreeConfig", "true"]);
    git(
        &d,
        &["config", "--worktree", "core.sparseCheckout", "false"],
    );
    let h = host(t.path());
    let ok = run(&h, &d, &["status"]);
    assert!(ok.ok, "{}", ok.err);
    git(&d, &["config", "--worktree", "filter.x.clean", "cat"]);
    let r = run(&h, &d, &["status"]);
    assert!(!r.ok);
    assert_eq!(r.refused_key.as_deref(), Some("filter.<...>.clean"));
}

#[cfg(unix)]
#[test]
fn ts_host_git_an_object_the_repository_lacks_is_not_downloaded_unless_the_caller_asks_for_it() {
    let t = Tmp::new("hg-lazy");
    let d = repo(t.path(), "r");
    let id = commit_file(&d);
    let (url, asked) = answering("404 Not Found");
    lack(&d, &url, &id);
    let h = host(t.path());
    let read = |lazy_fetch| {
        h.run(
            &d,
            &["-c", "protocol.http.allow=always", "cat-file", "-p", &id],
            &HostGitOptions {
                lazy_fetch,
                ..HostGitOptions::default()
            },
        )
    };
    assert!(!read(false).ok);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    read(true);
    assert!(asked.load(Ordering::SeqCst) > 0);
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_call_that_runs_out_of_time_ends_with_gits_process_group() {
    use std::io::Read as _;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let t = Tmp::new("hg-late");
    git(t.path(), &["init", "-q", "--bare", "."]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bound");
    let url = format!("http://{}/r.git", listener.local_addr().expect("address"));
    let (ended, closed) = mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let ended = ended.clone();
            // Never answers; hears when the client has gone.
            std::thread::spawn(move || {
                let mut chunk = [0; 4096];
                while stream.read(&mut chunk).is_ok_and(|n| n > 0) {}
                // The test may be over.
                let _ = ended.send(());
            });
        }
    });
    let started = Instant::now();
    let r = host(t.path()).own_git(
        t.path(),
        &["-c", "protocol.http.allow=always", "ls-remote", &url],
        &OwnGitOptions {
            timeout: Duration::from_secs(1),
            ..OwnGitOptions::default()
        },
    );
    assert!(!r.ok);
    assert_eq!(r.err, "git gave no answer in time");
    assert!(started.elapsed() < Duration::from_secs(5));
    closed
        .recv_timeout(Duration::from_secs(2))
        .expect("the transport helper ended with git");
    assert!(closed.try_recv().is_err());
}

#[test]
fn ts_host_git_the_hooks_folder_of_a_host_git_call_holds_nothing() {
    let p = empty_hooks_dir(None).expect("a hooks folder");
    assert!(!p.join("pre-commit").exists());
}

#[test]
fn ts_host_git_the_ssh_command_never_asks() {
    for (command, quiet) in [
        ("ssh", "ssh -o BatchMode=yes -o ConnectTimeout=15"),
        (
            "ssh -i key -o BatchMode=no",
            "ssh -o BatchMode=yes -o ConnectTimeout=15 -i key -o BatchMode=no",
        ),
        (
            "\"C:/Program Files/OpenSSH/ssh.exe\" -i key",
            "\"C:/Program Files/OpenSSH/ssh.exe\" -o BatchMode=yes -o ConnectTimeout=15 -i key",
        ),
        ("'C:\\PuTTY\\plink.exe'", "'C:\\PuTTY\\plink.exe' -batch"),
        ("TortoisePlink.exe", "TortoisePlink.exe"),
        (
            "my-ssh --work",
            "my-ssh --work -o BatchMode=yes -o ConnectTimeout=15",
        ),
    ] {
        assert_eq!(batch_ssh(command), quiet);
    }
}

#[test]
fn char_host_git_a_folder_outside_any_repository_gets_gits_own_answer() {
    let t = Tmp::new("hg-out");
    let r = run(&host(t.path()), t.path(), &["status"]);
    assert_eq!((r.ok, r.code, r.refused.as_deref()), (false, 128, None));
    assert!(r.err.contains("not a git repository"), "{}", r.err);
}

#[test]
fn char_host_git_top_takes_no_repository_around_the_folder() {
    let t = Tmp::new("hg-top");
    let d = repo(t.path(), "r");
    fs::create_dir_all(d.join("sub/.git")).expect("an empty .git");
    let h = host(t.path());
    let top = HostGitOptions {
        top: true,
        ..HostGitOptions::default()
    };
    let r = h.run(&d.join("sub"), &["status"], &top);
    assert_eq!(
        (r.ok, r.err.as_str(), r.refused.as_deref()),
        (false, "not a git repository", None)
    );
    assert!(h.run(&d, &["status"], &top).ok);
    assert!(run(&h, &d.join("sub"), &["status"]).ok);
}

#[test]
fn char_host_git_stdin_reaches_git_and_output_past_the_cap_is_cut() {
    let t = Tmp::new("hg-cap");
    let d = repo(t.path(), "r");
    let id = commit_file(&d);
    let h = host(t.path());
    let stdin = format!("{id}\n").repeat(20_000);
    let all = h.run(
        &d,
        &["cat-file", "--batch-check"],
        &HostGitOptions {
            stdin: Some(&stdin),
            ..HostGitOptions::default()
        },
    );
    assert!(all.ok && !all.capped, "{}", all.err);
    assert_eq!(all.out.lines().count(), 20_000);
    let cut = h.run(
        &d,
        &["cat-file", "--batch-check"],
        &HostGitOptions {
            stdin: Some(&stdin),
            cap: 100,
            ..HostGitOptions::default()
        },
    );
    assert!(cut.ok && cut.capped);
    assert_eq!(Some(cut.out.as_str()), all.out.get(..100));
    let exact = h.run(
        &d,
        &["cat-file", "-p", &id],
        &HostGitOptions {
            cap: 2,
            ..HostGitOptions::default()
        },
    );
    assert_eq!((exact.out.as_str(), exact.capped), ("a\n", false));
}

#[test]
fn char_host_git_only_an_absolute_git_is_started() {
    let t = Tmp::new("hg-bare");
    let mut h = host(t.path());
    h.git = "git".into();
    let r = run(&h, t.path(), &["status"]);
    assert_eq!(r.err, "git was not given by its absolute path");
    assert!(!r.ok);
    h.git = t.path().join("no-git");
    let r = h.own_git(t.path(), &["status"], &OwnGitOptions::default());
    assert_eq!((r.ok, r.code, r.refused.as_deref()), (false, -1, None));
}

#[cfg(unix)]
#[test]
fn char_host_git_a_network_call_gets_the_users_ssh_and_tokens_and_asks_nothing() {
    let t = Tmp::new("hg-net");
    git(t.path(), &["init", "-q", "--bare", "."]);
    let mut h = host(t.path());
    for (k, v) in [
        ("GH_TOKEN", "token-1"),
        ("OPENAI_API_KEY", "key-2"),
        ("GIT_SSH", "/opt/my ssh"),
        ("SSH_ASKPASS", "/opt/ask"),
        ("https_proxy", "http://proxy.invalid:1"),
        ("GIT_DIR", "/elsewhere"),
    ] {
        h.env.insert(k.into(), v.into());
    }
    let dump = |o: &OwnGitOptions<'_>| {
        let r = h.own_git(t.path(), &["-c", "alias.dump=!env", "dump"], o);
        assert!(r.ok, "{}", r.err);
        r.out
    };
    let local = dump(&OwnGitOptions::default());
    for absent in [
        "token-1",
        "key-2",
        "proxy.invalid",
        "/opt/my ssh",
        "/elsewhere",
    ] {
        assert!(!local.contains(absent), "{absent}");
    }
    let network = dump(&OwnGitOptions {
        network: Some(""),
        ..OwnGitOptions::default()
    });
    for line in [
        "GH_TOKEN=token-1",
        "https_proxy=http://proxy.invalid:1",
        "GIT_SSH_COMMAND='/opt/my ssh' -o BatchMode=yes -o ConnectTimeout=15",
        "GIT_CONFIG_NOSYSTEM=1",
        "GIT_CONFIG_GLOBAL=/dev/null",
        "GIT_HTTP_LOW_SPEED_TIME=65",
    ] {
        assert!(network.lines().any(|l| l == line), "{line}");
    }
    for absent in ["key-2", "SSH_ASKPASS=", "/elsewhere"] {
        assert!(!network.contains(absent), "{absent}");
    }
    let own_command = dump(&OwnGitOptions {
        network: Some("plink -P 2"),
        ..OwnGitOptions::default()
    });
    assert!(
        own_command
            .lines()
            .any(|l| l == "GIT_SSH_COMMAND=plink -batch -P 2")
    );
}

#[cfg(unix)]
#[test]
fn char_host_git_another_objects_folder_is_read_whatever_its_name() {
    let t = Tmp::new("hg-alt");
    let d = repo(t.path(), "a:b \"c\"");
    let id = commit_file(&d);
    let own = t.path().join("own");
    fs::create_dir_all(&own).expect("folder");
    git(&own, &["init", "-q", "--bare", "."]);
    let r = host(t.path()).own_git(
        &own,
        &["cat-file", "-p", &id],
        &OwnGitOptions {
            objects: Some(&d.join(".git/objects")),
            ..OwnGitOptions::default()
        },
    );
    assert_eq!(r.out, "a\n", "{}", r.err);
}

#[test]
fn char_host_git_a_ref_format_other_than_gits_two_names_is_refused() {
    let t = Tmp::new("hg-refs");
    let other = repo(t.path(), "other");
    let d = repo(t.path(), "r");
    git(&d, &["config", "core.repositoryformatversion", "1"]);
    let h = host(t.path());
    git(&d, &["config", "extensions.refStorage", "files"]);
    let plain = run(&h, &d, &["status"]);
    assert!(plain.ok, "{}", plain.err);
    let elsewhere = format!("files://{}", slashed(&other.join(".git")));
    git(&d, &["config", "extensions.refStorage", &elsewhere]);
    let r = run(&h, &d, &["log", "--format=%s"]);
    assert!(!r.ok);
    assert_eq!(r.refused_key.as_deref(), Some("extensions.refstorage"));
}

#[cfg(unix)]
#[test]
fn char_host_git_objects_borrowed_from_outside_the_repository_are_refused() {
    let t = Tmp::new("hg-borrow");
    let other = repo(t.path(), "other");
    let d = repo(t.path(), "r");
    let tree = t.path().join("r.trees/one");
    git(&d, &["worktree", "add", "-q", &slashed(&tree)]);
    fs::create_dir_all(d.join(".git/more/objects/info")).expect("made");
    let list = d.join(".git/objects/info/alternates");
    let h = host(t.path());
    let status = |dir: &Path, lines: &str| {
        fs::write(&list, lines).expect("written");
        run(&h, dir, &["status"])
    };
    for inside in [
        "../more/objects\n",
        "# a comment\n\n../more/objects\n",
        &format!("{}\n", slashed(&d.join(".git/more/objects"))),
    ] {
        for dir in [&d, &tree] {
            let r = status(dir, inside);
            assert!(r.ok, "{inside:?}: {}", r.err);
        }
    }
    let away = slashed(&other.join(".git/objects"));
    std::os::unix::fs::symlink(&away, d.join("link")).expect("linked");
    for outside in [
        format!("{away}\n"),
        "../../../other/.git/objects\n".to_owned(),
        format!("\"{away}\"\n"),
        "../../link\n".to_owned(),
        "../../link/../objects\n".to_owned(),
        "../nothing\n".to_owned(),
    ] {
        for dir in [&d, &tree] {
            let r = status(dir, &outside);
            assert!(
                !r.ok
                    && r.refused
                        .as_deref()
                        .is_some_and(|w| w.contains("alternates")),
                "{outside:?}: {:?} {}",
                r.refused,
                r.err
            );
        }
    }
    // A borrowed folder's own list counts too.
    fs::write(d.join(".git/more/objects/info/alternates"), &away).expect("written");
    assert!(status(&d, "../more/objects\n").refused.is_some());
}

#[cfg(unix)]
#[test]
fn char_host_git_a_git_folder_that_names_another_common_folder_is_refused() {
    let t = Tmp::new("hg-common");
    let other = repo(t.path(), "other");
    git(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
    let lib = repo(t.path(), "lib");
    let d = repo(t.path(), "r");
    git(&d, &["submodule", "add", "-q", &slashed(&lib), "sub"]);
    let linked = t.path().join("linked");
    git(&d, &["worktree", "add", "-q", &slashed(&linked)]);
    let lane = t.path().join("r.lucid-worktrees/one");
    git(&d, &["worktree", "add", "-q", &slashed(&lane)]);
    let h = host(t.path());
    for dir in [&d, &d.join("sub"), &linked, &lane] {
        let r = run(&h, dir, &["log", "--format=%s"]);
        assert!(r.ok, "{}: {:?} {}", dir.display(), r.refused, r.err);
    }
    let log = |dir: &Path| run(&h, dir, &["log", "--all", "--format=%s"]);
    let refused = |r: HostGitResult| {
        assert!(!r.ok && !r.out.contains("theirs"), "{}", r.out);
        assert!(
            r.refused
                .as_deref()
                .is_some_and(|w| w.contains("commondir")),
            "{:?}",
            r.refused
        );
    };
    let common = slashed(&other.join(".git"));
    for text in [common.as_str(), "../../other/.git", "."] {
        fs::write(d.join(".git/commondir"), format!("{text}\n")).expect("written");
        refused(log(&d));
    }
    // The same folder reached through a link.
    fs::write(d.join(".git/commondir"), format!("{common}\n")).expect("written");
    fs::rename(d.join(".git"), d.join("kept")).expect("moved");
    std::os::unix::fs::symlink(d.join("kept"), d.join(".git")).expect("linked");
    refused(log(&d));
}

#[cfg(unix)]
#[test]
fn char_host_git_own_git_reads_no_objects_borrowed_from_outside() {
    let t = Tmp::new("hg-own-borrow");
    let other = repo(t.path(), "other");
    let id = commit_file(&other);
    let d = repo(t.path(), "r");
    let own = t.path().join("own");
    fs::create_dir_all(&own).expect("folder");
    git(&own, &["init", "-q", "--bare", "."]);
    let h = host(t.path());
    let read = || {
        h.own_git(
            &own,
            &["cat-file", "-p", &id],
            &OwnGitOptions {
                objects: Some(&d.join(".git/objects")),
                ..OwnGitOptions::default()
            },
        )
    };
    let list = d.join(".git/objects/info/alternates");
    fs::write(&list, slashed(&other.join(".git/objects"))).expect("written");
    let r = read();
    assert!(!r.ok && r.out.is_empty(), "{}", r.out);
    assert!(
        r.refused
            .as_deref()
            .is_some_and(|w| w.contains("alternates")),
        "{:?}",
        r.refused
    );
    // Its own folders are read.
    let more = d.join(".git/more/objects/info");
    fs::create_dir_all(&more).expect("made");
    fs::write(&list, "../more/objects\n").expect("written");
    let r = read();
    assert_eq!(r.refused, None);
}

#[cfg(unix)]
#[test]
fn char_host_git_a_lazy_fetch_asks_for_no_password() {
    let t = Tmp::new("hg-ask");
    let d = repo(t.path(), "r");
    let id = commit_file(&d);
    let (url, asked) = answering("401 Unauthorized");
    lack(&d, &url, &id);
    let marker = t.path().join("asked");
    let ask = t.path().join("ask.sh");
    script(
        &ask,
        &format!("echo \"$1\" >> \"{}\"; echo x", slashed(&marker)),
    );
    let global = t.path().join("global");
    fs::write(&global, format!("[core]\n\taskPass = {}\n", slashed(&ask))).expect("written");
    let mut h = host(t.path());
    h.env.insert("SSH_ASKPASS".into(), slashed(&ask));
    let read = |env: &[(&str, &str)]| {
        h.run(
            &d,
            &["-c", "protocol.http.allow=always", "cat-file", "-p", &id],
            &HostGitOptions {
                lazy_fetch: true,
                env,
                ..HostGitOptions::default()
            },
        )
    };
    assert!(!read(&[]).ok);
    assert!(!read(&[("GIT_CONFIG_GLOBAL", &slashed(&global))]).ok);
    assert!(asked.load(Ordering::SeqCst) > 0, "the remote was reached");
    assert!(!marker.exists(), "a password was asked for");
}

/// Runs itself again with a temporary folder that holds a `.git` file.
#[cfg(unix)]
#[test]
fn char_host_git_the_config_check_does_not_depend_on_the_temporary_folder() {
    const NAME: &str = "char_host_git_the_config_check_does_not_depend_on_the_temporary_folder";
    if std::env::var_os("LW_OWN_TMP").is_some() {
        let t = Tmp::new("hg-tmp");
        let d = repo(t.path(), "r");
        let r = run(&host(t.path()), &d, &["status"]);
        assert!(r.ok, "{:?} {}", r.refused, r.err);
        return;
    }
    let t = Tmp::new("hg-tmp-outer");
    fs::write(t.path().join(".git"), "not a gitfile\n").expect("written");
    let again = std::process::Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", NAME])
        .env("TMPDIR", t.path())
        .env("LW_OWN_TMP", "1")
        .output()
        .expect("ran");
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stdout)
    );
}

#[cfg(unix)]
#[test]
fn char_host_git_a_hook_that_ignores_the_stop_signal_is_killed_at_the_limit() {
    use std::time::{Duration, Instant};

    let t = Tmp::new("hg-kill");
    let d = repo(t.path(), "r");
    let pids = t.path().join("pids");
    let file = slashed(&pids);
    script(
        &d.join(".git/hooks/pre-commit"),
        &format!("trap '' TERM\necho $$ > \"{file}\"\nsleep 30 &\necho $! >> \"{file}\"\nwait"),
    );
    let started = Instant::now();
    let r = commit(
        &host(t.path()),
        &d,
        &HostGitOptions {
            timeout: Duration::from_secs(2),
            ..with_hooks()
        },
    );
    assert!(!r.ok);
    assert_eq!(r.err, "git gave no answer in time");
    assert!(started.elapsed() < Duration::from_secs(10));
    let alive = |pid: &str| {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .expect("kill ran")
            .success()
    };
    let pids = fs::read_to_string(&pids).expect("the hook ran");
    let pids: Vec<&str> = pids.split_whitespace().collect();
    assert_eq!(pids.len(), 2);
    // A killed process stays listed until it is reaped.
    let until = Instant::now() + Duration::from_secs(3);
    while pids.iter().any(|p| alive(p)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    for pid in pids {
        assert!(!alive(pid), "{pid} is still running");
    }
}

#[cfg(unix)]
#[test]
fn char_host_git_a_folder_name_is_taken_as_git_prints_it() {
    let t = Tmp::new("hg-blank");
    let plain = repo(t.path(), "r");
    let blank = repo(t.path(), "r ");
    commit_file(&blank);
    let h = host(t.path());
    let found = h.repo_paths(&blank, HOST_GIT_TIMEOUT).expect("found");
    assert_eq!(found.top, fs::canonicalize(&blank).expect("real"));
    assert!(run(&h, &blank, &["ls-files"]).out.contains("a.txt"));
    assert_eq!(run(&h, &plain, &["ls-files"]).out, "");
    let broken = repo(t.path(), "line\nbreak");
    let r = run(&h, &broken, &["status"]);
    assert!(!r.ok);
    assert!(
        r.refused
            .as_deref()
            .is_some_and(|w| w.contains("line break")),
        "{:?}",
        r.refused
    );
}

/// The `commondir` file is there while git looks for the repository and gone when the check comes.
#[cfg(unix)]
#[test]
fn char_host_git_the_common_folder_git_found_must_be_the_git_folder() {
    let t = Tmp::new("hg-common-found");
    let other = repo(t.path(), "other");
    commit_file(&other);
    let d = repo(t.path(), "r");
    let redirect = d.join(".git/commondir");
    fs::write(&redirect, format!("{}\n", slashed(&other.join(".git")))).expect("written");
    let wrapper = t.path().join("git-wrapper");
    let mut h = host(t.path());
    script(
        &wrapper,
        &format!(
            "'{}' \"$@\"; code=$?\ncase \"$*\" in *--git-common-dir*) rm -f '{}' ;; esac\nexit $code",
            h.git.display(),
            redirect.display()
        ),
    );
    h.git = wrapper;
    let r = h.run(&d, &["log", "--all"], &HostGitOptions::default());
    assert!(!redirect.exists(), "the wrapper took the file away");
    assert!(
        r.refused
            .as_deref()
            .is_some_and(|w| w.contains("commondir")),
        "{r:?} {}",
        r.out
    );
}
