// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/host_git.test.ts (`ts_`), plus the parts of desktop/host_git_sites.test.ts that
// have a caller here. Real git on temp repositories; the servers listen on loopback.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::Tmp;
use lucid_workspace::git_broker::{plan_git_call, refused_git_call};
use lucid_workspace::host_git::*;

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn git(cwd: &str, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn repo(t: &Tmp, name: &str) -> String {
    let dir = s(&t.path().join(name));
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
    dir
}

fn git_path() -> PathBuf {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(name))
        .find(|p| p.is_absolute() && p.is_file())
        .unwrap()
}

/// Host git with `home` as the user's home folder.
fn host(home: &Path, extra: &[(&str, &str)]) -> HostGit {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.remove("XDG_CONFIG_HOME");
    env.insert("HOME".to_owned(), s(home));
    for &(k, v) in extra {
        env.insert(k.to_owned(), v.to_owned());
    }
    HostGit {
        git: git_path(),
        env,
        provider_names: Ok(Vec::new()),
        hooks_dir: empty_hooks_dir(Some(home)).unwrap(),
    }
}

#[cfg(unix)]
fn hook(path: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
const COMMIT: [&str; 9] = [
    "-c",
    "user.name=t",
    "-c",
    "user.email=t@t",
    "-c",
    "commit.gpgsign=false",
    "commit",
    "-q",
    "--allow-empty",
];

#[cfg(unix)]
fn commit(git: &HostGit, dir: &str, options: &HostOptions<'_>) -> GitRun {
    let args = [&COMMIT[..], &["-m", "x"]].concat();
    git.run(dir, &args, options)
}

#[cfg(unix)]
const HOOKS: HostOptions<'static> = HostOptions {
    timeout: None,
    repo_hooks: true,
    writes_config: false,
    top: false,
    lazy_fetch: false,
    stdin: None,
    env: &[],
};

fn refused(run: &GitRun, key: &str) {
    assert!(!run.ok, "{}", run.err);
    assert_eq!(run.refused_key.as_deref(), Some(key), "{}", run.err);
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_repository_hook_gets_no_provider_key_and_no_lucid_token() {
    let t = Tmp::new("hostgit-env");
    let dir = repo(&t, "repo");
    let dump = s(&t.path().join("hook-env.txt"));
    hook(
        &format!("{dir}/.git/hooks/pre-commit"),
        &format!("env > '{dump}'"),
    );
    let mut git = host(
        t.path(),
        &[
            ("HOSTGIT_TEST_PROVIDER", "provider-secret-1"),
            ("HOSTGIT_TEST_API_KEY", "shape-secret-2"),
            ("LUCID_HOSTGIT_TEST_TOKEN", "lucid-secret-3"),
            ("HOSTGIT_TEST_KEEP", "kept-4"),
        ],
    );
    git.provider_names = Ok(vec!["HOSTGIT_TEST_PROVIDER".to_owned()]);
    let options = HostOptions {
        env: &[("HOSTGIT_TEST_CALLER", "caller-5")],
        ..HOOKS
    };
    let run = commit(&git, &dir, &options);
    assert!(run.ok, "{}", run.err);
    let env = t.read("hook-env.txt");
    for secret in ["provider-secret-1", "shape-secret-2", "lucid-secret-3"] {
        assert!(!env.contains(secret), "{secret}");
    }
    for kept in ["HOSTGIT_TEST_KEEP=kept-4", "HOSTGIT_TEST_CALLER=caller-5"] {
        assert!(env.contains(kept), "{kept}");
    }
    assert!(env.lines().any(|l| l.starts_with("PATH=")));
    assert!(env.lines().any(|l| l.starts_with("HOME=")));
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_repository_hooks_path_refuses_a_repo_hooks_call_and_nothing_runs() {
    let t = Tmp::new("hostgit-hp");
    let dir = repo(&t, "repo");
    git(&dir, &["config", "core.hooksPath", ".githooks"]);
    let marker = s(&t.path().join("ran"));
    std::fs::create_dir(format!("{dir}/.githooks")).unwrap();
    hook(
        &format!("{dir}/.githooks/pre-commit"),
        &format!("echo ran > '{marker}'"),
    );
    let host = host(t.path(), &[]);
    let run = commit(&host, &dir, &HOOKS);
    assert!(!run.ok);
    assert!(run.refused.unwrap().contains("\"core.hookspath\""));
    assert!(!Path::new(&marker).exists());
    let status = host.run(&dir, &["status", "--porcelain"], &HostOptions::default());
    assert!(status.ok && status.refused.is_none(), "{}", status.err);
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_repo_hooks_call_does_not_hold_the_config_a_hook_can_write_it() {
    let t = Tmp::new("hostgit-cfg");
    let dir = repo(&t, "repo");
    hook(
        &format!("{dir}/.git/hooks/pre-commit"),
        "git config --local core.abbrev 9 || exit 7",
    );
    let run = commit(&host(t.path(), &[]), &dir, &HOOKS);
    assert_eq!((run.code, run.refused), (0, None), "{}", run.err);
    assert_eq!(git(&dir, &["config", "--local", "core.abbrev"]), "9");
}

#[test]
fn ts_host_git_provider_names_that_cannot_be_read_refuse_the_call_before_git_runs() {
    let t = Tmp::new("hostgit-names");
    let mut host = host(t.path(), &[]);
    host.provider_names = Err("settings unreadable".to_owned());
    // No git exists there: the refusal comes first.
    host.git = t.path().join("no-git");
    let dir = s(t.path());
    for run in [
        host.run(&dir, &["status"], &HostOptions::default()),
        host.own(&dir, &["status"], &OwnOptions::default()),
    ] {
        assert!(!run.ok);
        assert!(run.refused.unwrap().contains("settings unreadable"));
    }
    assert!(
        host.repo_paths(&dir, None)
            .unwrap_err()
            .contains("settings unreadable")
    );
}

#[test]
fn ts_host_git_overridden_and_inert_keys_pass_hooks_path_only_when_no_repository_hook_runs() {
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
    assert_eq!(host_refused_config_key(&ok, false), None);
    assert_eq!(host_refused_config_key(&ok, true), Some("core.hookspath"));
    let rest: Vec<&str> = ok.into_iter().filter(|k| *k != "core.hookspath").collect();
    assert_eq!(host_refused_config_key(&rest, true), None);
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
    for hooks in [false, true] {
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
        for hooks in [false, true] {
            assert_eq!(host_refused_config_key(&[key], hooks), Some(key));
        }
    }
}

#[cfg(unix)]
#[test]
fn ts_host_git_an_editor_starts_nothing() {
    let t = Tmp::new("hostgit-editor");
    let dir = repo(&t, "r");
    let marker = s(&t.path().join("ran"));
    git(
        &dir,
        &["config", "core.editor", &format!("touch '{marker}' #")],
    );
    let host = host(t.path(), &[]);
    for args in [&["log", "-1"][..], &["status"]] {
        let run = host.run(&dir, args, &HostOptions::default());
        assert!(run.ok, "{}", run.err);
    }
    let args = [&COMMIT[..], &["-e", "-m", "x"]].concat();
    let run = host.run(&dir, &args, &HOOKS);
    assert!(run.ok, "{}", run.err);
    assert!(!Path::new(&marker).exists());
}

#[test]
fn ts_host_git_an_alias_named_like_the_users_login_helper_refuses_the_call_with_the_key_named() {
    let t = Tmp::new("hostgit-alias");
    let dir = repo(&t, "r");
    for (key, value) in [
        ("remote.origin.url", "http://127.0.0.1:9/r.git"),
        ("remote.origin.promisor", "true"),
        ("extensions.partialclone", "origin"),
        ("core.repositoryformatversion", "1"),
        ("alias.credential-not-installed", "!false"),
    ] {
        git(&dir, &["config", key, value]);
    }
    let lazy = HostOptions {
        lazy_fetch: true,
        ..HostOptions::default()
    };
    let run = host(t.path(), &[]).run(&dir, &["cat-file", "-p", "HEAD"], &lazy);
    refused(&run, "alias.credential-not-installed");
}

#[test]
fn ts_host_git_an_alias_named_like_a_command_in_the_users_filter_refuses_the_call() {
    let t = Tmp::new("hostgit-filter");
    let dir = repo(&t, "r");
    git(&dir, &["config", "alias.not-installed", "!false"]);
    t.write(
        ".gitconfig",
        "[filter \"big\"]\n\tclean = git not-installed clean -- %f\n",
    );
    let run = host(t.path(), &[]).run(&dir, &["diff", "HEAD"], &HostOptions::default());
    refused(&run, "alias.not-installed");
}

#[test]
fn ts_host_git_core_worktree_a_submodule_is_read_a_foreign_work_tree_is_refused() {
    let t = Tmp::new("hostgit-tree");
    let lib = repo(&t, "lib");
    let outer = repo(&t, "outer");
    git(&outer, &["submodule", "add", "-q", &lib, "sub"]);
    let host = host(t.path(), &[]);
    let top = HostOptions {
        top: true,
        ..HostOptions::default()
    };
    let sub = s(&Path::new(&outer).join("sub"));
    let run = host.run(&sub, &["log", "--format=%s"], &top);
    assert_eq!(run.out.trim(), "one", "{}", run.err);
    let dir = repo(&t, "home/r");
    let home = s(&t.path().join("home"));
    git(&dir, &["config", "core.worktree", &home]);
    refused(
        &host.run(&dir, &["status"], &HostOptions::default()),
        "core.worktree",
    );
}

#[test]
fn ts_host_git_extensions_worktree_config_the_work_trees_own_settings_are_checked_too() {
    let t = Tmp::new("hostgit-wtc");
    let dir = repo(&t, "r");
    git(&dir, &["config", "extensions.worktreeConfig", "true"]);
    git(
        &dir,
        &["config", "--worktree", "core.sparseCheckout", "false"],
    );
    let host = host(t.path(), &[]);
    assert!(host.run(&dir, &["status"], &HostOptions::default()).ok);
    git(&dir, &["config", "--worktree", "filter.x.clean", "cat"]);
    refused(
        &host.run(&dir, &["status"], &HostOptions::default()),
        "filter.<...>.clean",
    );
}

#[test]
fn ts_host_git_an_object_the_repository_lacks_is_not_downloaded_unless_asked_for() {
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let t = Tmp::new("hostgit-lazy");
    let dir = repo(&t, "r");
    t.write("r/a.txt", "a\n");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "two"]);
    let id = git(&dir, &["rev-parse", "HEAD:a.txt"]);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/r.git", server.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    std::thread::spawn(move || {
        for connection in server.incoming().take(8) {
            let mut connection = connection.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let _ = connection.read(&mut [0; 4096]);
            let _ = connection.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    for (key, value) in [
        ("remote.origin.url", url.as_str()),
        ("remote.origin.promisor", "true"),
        ("extensions.partialclone", "origin"),
        ("core.repositoryformatversion", "1"),
    ] {
        git(&dir, &["config", key, value]);
    }
    let (folder, file) = id.split_at(2);
    std::fs::remove_file(Path::new(&dir).join(".git/objects").join(folder).join(file)).unwrap();
    let host = host(t.path(), &[]);
    let read = |lazy_fetch| {
        let options = HostOptions {
            lazy_fetch,
            ..HostOptions::default()
        };
        host.run(
            &dir,
            &["-c", "protocol.http.allow=always", "cat-file", "-p", &id],
            &options,
        )
    };
    assert!(!read(false).ok);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    read(true);
    if cfg!(unix) {
        assert!(asked.load(Ordering::SeqCst) > 0);
    }
}

#[cfg(unix)]
#[test]
fn ts_host_git_a_call_that_runs_out_of_time_ends_with_gits_process_group() {
    use std::io::Read;
    use std::time::{Duration, Instant};
    let t = Tmp::new("hostgit-late");
    let dir = s(t.path());
    git(&dir, &["init", "-q", "--bare"]);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/r.git", server.local_addr().unwrap());
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut connection, _) = server.accept().unwrap();
        connection
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut bytes = [0; 4096];
        // Reads the request and never answers; end of file means the client is gone.
        while connection.read(&mut bytes).is_ok_and(|n| n > 0) {}
        ended.send(()).unwrap();
    });
    let options = OwnOptions {
        timeout: Some(Duration::from_secs(1)),
        ..OwnOptions::default()
    };
    let started = Instant::now();
    let run = host(t.path(), &[]).own(
        &dir,
        &["-c", "protocol.http.allow=always", "ls-remote", &url],
        &options,
    );
    assert_eq!(
        (run.ok, run.err.as_str()),
        (false, "git gave no answer in time")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    end.recv_timeout(Duration::from_secs(3))
        .expect("the transport helper ended with git");
}

#[test]
fn ts_host_git_the_hooks_folder_of_a_host_git_call_holds_nothing() {
    let t = Tmp::new("hostgit-hooks");
    let hooks = empty_hooks_dir(Some(t.path())).unwrap();
    assert!(!Path::new(&hooks).join("pre-commit").exists());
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
        assert_eq!(batch_ssh(command), quiet, "{command}");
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

#[cfg(windows)]
#[test]
fn ts_report_copy_host_gits_hooks_folder_on_windows_is_in_the_data_folder_and_empty() {
    let t = Tmp::new("hostgit-win");
    let first = empty_hooks_dir(Some(t.path())).unwrap();
    assert!(Path::new(&first).starts_with(t.path().join("git-no-hooks")));
    assert_eq!(empty_hooks_dir(Some(t.path())).unwrap(), first);
    std::fs::write(Path::new(&first).join("pre-commit"), "").unwrap();
    let second = empty_hooks_dir(Some(t.path())).unwrap();
    assert_ne!(second, first);
    assert_eq!(std::fs::read_dir(second).unwrap().count(), 0);
}

#[cfg(not(windows))]
#[test]
fn ts_report_copy_elsewhere_the_hooks_folder_is_the_null_device() {
    assert_eq!(empty_hooks_dir(None).unwrap(), "/dev/null");
}

#[cfg(unix)]
#[test]
fn char_host_git_a_call_with_a_file_size_limit_writes_no_larger_file() {
    let t = Tmp::new("host-git-limit");
    let repo = s(&t.path().join("r.git"));
    let git = host(t.path(), &[]);
    let made = git.own(&repo, &["init", "--bare", "-q"], &OwnOptions::default());
    assert!(made.ok, "{}", made.err);
    // Text that does not compress below the limit.
    let mut state = 1_u64;
    let text: String = (0..60_000)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            char::from(b'!' + u8::try_from(state >> 58).unwrap_or(0))
        })
        .collect();
    let write = |max_file| {
        let options = OwnOptions {
            stdin: Some(&text),
            max_file,
            ..OwnOptions::default()
        };
        git.own(&repo, &["hash-object", "-w", "--stdin"], &options)
    };
    assert!(!write(Some(4096)).ok);
    assert!(write(None).ok);
}
