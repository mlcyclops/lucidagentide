// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Real repositories, a fixed engine environment and small HTTP servers for the host git and repo_fs
// tests, and the runner of the original TypeScript (native/fixtures/lucid-workspace/host_git_ts.ts).
#![allow(dead_code, reason = "shared helpers: each test crate uses a subset")]
#![expect(clippy::unwrap_used, unreachable_pub, reason = "test helpers")]

#[cfg(unix)]
#[path = "../../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_workspace::host_git::HostGit;
use serde_json::{Value, json};

/// git by its absolute path, from PATH.
pub fn git_exe() -> PathBuf {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(name))
        .find(|p| p.is_absolute() && p.is_file())
        .expect("git on PATH")
}

/// An engine environment with nothing of the test runner's own but what a program needs to start;
/// `home` holds the user's settings.
pub fn engine_env(home: &Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = [
        "PATH",
        "PATHEXT",
        "SystemRoot",
        "SystemDrive",
        "ComSpec",
        "windir",
        "TEMP",
        "TMP",
        "TMPDIR",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_owned(), v)))
    .collect();
    let home_text = home.to_str().unwrap();
    env.insert("HOME".into(), home_text.into());
    env.insert("USERPROFILE".into(), home_text.into());
    env.insert("XDG_CONFIG_HOME".into(), format!("{home_text}/.config"));
    env
}

pub fn host(home: &Path) -> HostGit {
    HostGit {
        git: git_exe(),
        env: engine_env(home),
        provider_names: Ok(Vec::new()),
        data_root: None,
    }
}

/// Runs the fixture's own git in `dir`, with a fixed author and date; its trimmed stdout.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let home = std::env::temp_dir().join("lw-no-home");
    let out = Command::new(git_exe())
        .env_clear()
        .envs(engine_env(&home))
        .envs([
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z"),
            ("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z"),
        ])
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A repository at `base/name` with one empty commit.
pub fn repo(base: &Path, name: &str) -> PathBuf {
    let d = base.join(name);
    fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    git(&d, &["commit", "-q", "--allow-empty", "-m", "one"]);
    d
}

/// Adds `a.txt` and commits it; the blob's id.
pub fn commit_file(repo: &Path) -> String {
    fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "two"]);
    git(repo, &["rev-parse", "HEAD:a.txt"])
}

/// An executable shell script.
pub fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = format!("#!/bin/sh\n{body}\n");
    #[cfg(unix)]
    exec_file::executable(path, text);
    #[cfg(not(unix))]
    fs::write(path, text).unwrap();
}

/// `p` as a shell and a git config take it.
pub fn slashed(p: &Path) -> String {
    p.to_str().unwrap().replace('\\', "/")
}

/// Makes `repo` a partial clone of `url` that lacks the object `id`.
pub fn lack(repo: &Path, url: &str, id: &str) {
    for (key, value) in [
        ("remote.origin.url", url),
        ("remote.origin.promisor", "true"),
        ("extensions.partialclone", "origin"),
        ("core.repositoryformatversion", "1"),
    ] {
        git(repo, &["config", key, value]);
    }
    let object = repo.join(".git/objects").join(&id[..2]).join(&id[2..]);
    fs::remove_file(object).unwrap();
}

/// A local HTTP server that answers every request with `status`; the URL and the requests seen.
pub fn answering(status: &'static str) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/r.git", listener.local_addr().unwrap());
    let seen = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&seen);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            if stream.read(&mut request).is_ok_and(|n| n > 0) {
                count.fetch_add(1, Ordering::SeqCst);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"
                );
                // The client may have gone.
                let _ = stream.write_all(reply.as_bytes());
            }
        }
    });
    (url, seen)
}

/// What the original TypeScript answers for each case, run with `env` as the engine's environment.
pub fn typescript(env: &BTreeMap<String, String>, input: &Path, cases: &[Value]) -> Vec<Value> {
    fs::write(input, json!({ "cases": cases }).to_string()).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lucid-workspace/host_git_ts.ts");
    let out = Command::new("bun")
        .env_clear()
        .envs(env)
        .arg(script)
        .arg(input)
        .current_dir(input.parent().unwrap())
        .output()
        .expect("bun is on PATH (CI installs it)");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON on stdout")
}
