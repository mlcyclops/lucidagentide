// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/vault_env_import.test.ts`, except its route tests and the one that starts an agent, which belong
//! to modules that are not here; then what the port adds, and both engines on the same files (needs `bun` and
//! `git` on PATH). Fake secrets.

#![expect(
    clippy::unwrap_used,
    clippy::string_slice,
    clippy::indexing_slicing,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod vault_common;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_features::vault_env_import::*;
use lucid_vault::engine_vault::VaultSource;
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};
use lucid_vault::vault_store::workspace_ref;
use serde_json::{Value, json};
use vault_common::{Engine, bun};

const GH: &str = "ghp_FAKEfakeFAKEfake000000000000001A";
const GH_ALT: &str = "ghp_FAKEfakeFAKEfake000000000000002B";
const GL: &str = concat!("glpat-", "FAKEfakeFAKE0000003C");
const GROQ: &str = "gsk_FAKEfakeFAKEfake0000004D";
const STRIPE: &str = "sk_test_FAKEfakeFAKEfake0005E";
const DB: &str = "short";
const PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIFAKEFAKEFAKE0006F\n-----END PRIVATE KEY-----";

fn env_text() -> String {
    format!(
        "# app config\nexport GITHUB_TOKEN={GH}\nGH_TOKEN=\"{GH_ALT}\"\nGITLAB_TOKEN='{GL}' # gitlab\n\
         GROQ_API_KEY={GROQ}\nSTRIPE_SECRET_KEY={STRIPE}\nDB_PASSWORD={DB}\nSIGNING_KEY=\"{PEM}\"\n\
         EMPTY=\nPATH=/tmp/x\n"
    )
}

fn assert_no_value(text: &str) {
    for v in [GH, GH_ALT, GL, GROQ, STRIPE] {
        assert!(!text.contains(&v[4..v.len() - 4]), "{text}");
    }
    assert!(!text.contains("MIIFAKE"), "{text}");
}

fn git_program() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(if cfg!(windows) { "git.exe" } else { "git" }))
        .find(|p| p.is_file())
        .expect("git on PATH")
}

struct Bench {
    engine: Engine,
    files: EnvFiles,
}

impl std::ops::Deref for Bench {
    type Target = EnvFiles;
    fn deref(&self) -> &EnvFiles {
        &self.files
    }
}

fn files_of(e: &Engine, rename: fn(&Path, &Path) -> io::Result<()>) -> EnvFiles {
    EnvFiles::with_rename(
        Arc::clone(&e.store),
        Arc::clone(&e.env),
        e.host.clone(),
        Some(git_program()),
        e.scratch.0.join("data").join(MATERIALIZED_FILE),
        rename,
    )
}

fn plain_rename(a: &Path, b: &Path) -> io::Result<()> {
    fs::rename(a, b)
}

fn refused_rename(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::other("the file is locked"))
}

impl Bench {
    fn new() -> Bench {
        let engine = Engine::new();
        let files = files_of(&engine, plain_rename);
        Bench { engine, files }
    }

    fn workspace(&self, name: &str, env: &str) -> PathBuf {
        let ws = self.engine.scratch.0.join(name);
        fs::create_dir_all(&ws).unwrap();
        fs::write(ws.join(".env"), env).unwrap();
        // The usual form of a Windows path, which is what the module answers with.
        PathBuf::from(ws.to_str().unwrap().trim_start_matches(r"\\?\"))
    }

    fn import_all(&self, ws: &Path) -> EnvImportResult {
        self.import(ws, ".env", &EnvImportOptions::default())
            .expect("imported")
    }

    fn reference(&self, ws: &Path, name: &str) -> String {
        workspace_ref(
            self.engine.store.vault().crypto(),
            ws.to_str().unwrap(),
            name,
        )
        .unwrap()
    }

    fn journal(&self) -> Value {
        let file = self.engine.scratch.0.join("data").join(MATERIALIZED_FILE);
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }

    /// A workspace with these secrets in the vault, its file blank and ignored.
    fn ready(&self, name: &str, env: &str) -> PathBuf {
        let ws = self.workspace(name, env);
        let blank = EnvImportOptions {
            blank: true,
            ..EnvImportOptions::default()
        };
        self.import(&ws, ".env", &blank).expect("imported");
        fs::write(ws.join(".gitignore"), ".env\n").unwrap();
        ws
    }

    /// As after a crash: a new engine on the same files, which knows nothing of the old one's timers.
    fn after_a_crash(self) -> Bench {
        let Bench { engine, files } = self;
        // Not dropped: a dropped one blanks what it wrote.
        std::mem::forget(files);
        let files = files_of(&engine, plain_rename);
        Bench { engine, files }
    }
}

fn text(ws: &Path) -> String {
    fs::read_to_string(ws.join(".env")).unwrap()
}

fn only(names: &[&str]) -> EnvImportOptions {
    EnvImportOptions {
        names: Some(names.iter().map(|n| (*n).to_owned()).collect()),
        ..EnvImportOptions::default()
    }
}

fn names_of(all: &[EnvImported]) -> Vec<&str> {
    all.iter().map(|i| i.name.as_str()).collect()
}

fn git(ws: &Path, args: &[&str]) {
    let done = Command::new(git_program())
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(ws)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

// ---- scan ----

#[test]
fn ts_scan_names_slots_last4_and_status_never_a_value() {
    let b = Bench::new();
    let ws = b.workspace("app", &env_text());
    let scan = b.scan(&ws, ".env").unwrap();
    let wire = serde_json::to_value(&scan).unwrap();
    assert_no_value(&wire.to_string());
    let row = |name: &str| {
        let rows = wire["rows"].as_array().unwrap();
        rows.iter().find(|r| r["name"] == name).unwrap().clone()
    };
    assert_eq!(
        row("GITHUB_TOKEN"),
        json!({
            "name": "GITHUB_TOKEN", "line": 2, "slot": "git-host", "ref": "git_pat_github_com",
            "envName": "LUCID_GIT_PAT_GITHUB_COM", "kind": "pat", "host": "github.com", "last4": "001A",
            "status": "new",
        })
    );
    assert_eq!(row("GH_TOKEN")["blocked"], "same slot as GITHUB_TOKEN");
    assert_eq!(row("GITLAB_TOKEN")["ref"], "git_pat_gitlab_com");
    assert_eq!(row("GROQ_API_KEY")["slot"], "provider-key");
    assert_eq!(row("GROQ_API_KEY")["ref"], "key:GROQ_API_KEY");
    let own = b.reference(&ws, "STRIPE_SECRET_KEY");
    assert_eq!(row("STRIPE_SECRET_KEY")["ref"], own);
    assert_eq!(row("DB_PASSWORD").get("last4"), None);
    assert_eq!(row("SIGNING_KEY")["kind"], "pem");
    assert_eq!(row("EMPTY")["blocked"], "empty value");
    assert_eq!(row("PATH")["blocked"], "reserved name");
    let names: Vec<&str> = scan.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "GITHUB_TOKEN",
            "GH_TOKEN",
            "GITLAB_TOKEN",
            "GROQ_API_KEY",
            "STRIPE_SECRET_KEY",
            "DB_PASSWORD",
            "SIGNING_KEY",
            "EMPTY",
            "PATH"
        ]
    );
}

// ---- import ----

#[test]
fn ts_import_every_name_lands_in_its_slot() {
    let b = Bench::new();
    let ws = b.workspace("app", &env_text());
    let r = b.import_all(&ws);
    assert_no_value(&serde_json::to_string(&r).unwrap());
    let mut skipped: Vec<&str> = r.skipped.iter().map(|s| s.name.as_str()).collect();
    skipped.sort_unstable();
    assert_eq!(skipped, ["EMPTY", "GH_TOKEN", "PATH"]);
    assert_eq!(r.imported.len(), 6);
    let e = &b.engine;
    assert_eq!(e.get("git_pat_github_com").as_deref(), Some(GH));
    assert_eq!(e.get("git_pat_gitlab_com").as_deref(), Some(GL));
    assert_eq!(e.get("key:GROQ_API_KEY").as_deref(), Some(GROQ));
    let own = b.reference(&ws, "STRIPE_SECRET_KEY");
    assert_eq!(e.get(&own).as_deref(), Some(STRIPE));
    assert_eq!(
        e.get(&b.reference(&ws, "SIGNING_KEY")).as_deref(),
        Some(PEM)
    );
    let list = e.store.list();
    let meta = list.iter().find(|m| m.reference == own).unwrap();
    assert_eq!(meta.source, VaultSource::EnvImport);
    assert_eq!(meta.workspace.as_deref(), ws.to_str());
    assert_eq!(meta.env_name.as_deref(), Some("STRIPE_SECRET_KEY"));
    assert_eq!(meta.label, "STRIPE_SECRET_KEY (app)");
    // The engine's own environment has the user's keys, and nothing of the workspace.
    assert_eq!(e.env.get("LUCID_GIT_PAT_GITHUB_COM").as_deref(), Some(GH));
    assert_eq!(e.env.get("GROQ_API_KEY").as_deref(), Some(GROQ));
    assert_eq!(e.env.get("STRIPE_SECRET_KEY"), None);
    let again = b.scan(&ws, ".env").unwrap();
    let open = again.rows.iter().filter(|r| r.blocked.is_none());
    assert!(open.clone().count() == 6 && open.clone().all(|r| r.status == EnvStatus::Same));
}

#[test]
fn ts_import_two_workspaces_have_entries_of_their_own() {
    let b = Bench::new();
    let line = format!("STRIPE_SECRET_KEY={STRIPE}\n");
    let (one, two) = (b.workspace("alpha", &line), b.workspace("beta", &line));
    b.import_all(&one);
    b.import_all(&one);
    b.import_all(&two);
    let mut refs: Vec<String> = [&one, &two]
        .iter()
        .map(|ws| b.reference(ws, "STRIPE_SECRET_KEY"))
        .collect();
    refs.sort_unstable();
    let mut held: Vec<String> = b
        .engine
        .store
        .list()
        .into_iter()
        .map(|m| m.reference)
        .collect();
    held.sort_unstable();
    assert_eq!(held, refs);
}

#[test]
fn ts_import_blanking_keeps_names_comments_and_what_was_not_imported() {
    let b = Bench::new();
    let ws = b.workspace("app", &env_text());
    let options = EnvImportOptions {
        blank: true,
        ..only(&["GITHUB_TOKEN", "STRIPE_SECRET_KEY", "SIGNING_KEY"])
    };
    assert!(b.import(&ws, ".env", &options).unwrap().blanked);
    let expected = env_text()
        .replace(GH, "")
        .replace(STRIPE, "")
        .replace(&format!("\"{PEM}\""), "");
    assert_eq!(text(&ws), expected);
}

#[test]
fn ts_import_a_refused_write_changes_no_file() {
    let b = Bench::new();
    let ws = b.workspace("app", &env_text());
    // Its master key cannot be read.
    fs::write(b.engine.scratch.0.join("master.bin"), "short").unwrap();
    let options = EnvImportOptions {
        blank: true,
        gitignore: true,
        ..EnvImportOptions::default()
    };
    b.import(&ws, ".env", &options).unwrap_err();
    assert_eq!(text(&ws), env_text());
    assert!(!ws.join(".gitignore").exists());
}

#[test]
fn ts_import_the_file_is_added_to_gitignore_once() {
    let b = Bench::new();
    let ws = b.workspace("app", &format!("STRIPE_SECRET_KEY={STRIPE}\n"));
    // The last byte is no UTF-8: every byte that was there stays.
    fs::write(ws.join(".gitignore"), b"node_modules\xff").unwrap();
    let options = EnvImportOptions {
        gitignore: true,
        ..EnvImportOptions::default()
    };
    assert!(b.import(&ws, ".env", &options).unwrap().gitignored);
    let mut expected = b"node_modules\xff\n".to_vec();
    expected.extend(b"# secrets live in the LUCID vault (P-VAULT-ENV.1)\n/.env\n");
    assert_eq!(fs::read(ws.join(".gitignore")).unwrap(), expected);
    assert!(b.scan(&ws, ".env").unwrap().ignored);
    assert!(!b.import(&ws, ".env", &options).unwrap().gitignored);
}

#[test]
fn ts_import_a_blank_that_fails_after_the_store_is_reported() {
    let engine = Engine::new();
    let files = files_of(&engine, refused_rename);
    let b = Bench { engine, files };
    let before = format!("STRIPE_SECRET_KEY={STRIPE}\nGROQ_API_KEY={GROQ}\n");
    let ws = b.workspace("app", &before);
    let options = EnvImportOptions {
        blank: true,
        gitignore: true,
        ..EnvImportOptions::default()
    };
    let r = b.import(&ws, ".env", &options).unwrap();
    assert_eq!(names_of(&r.imported), ["STRIPE_SECRET_KEY", "GROQ_API_KEY"]);
    assert!(!r.blanked && r.gitignored);
    let why = r.file_problem.unwrap();
    assert!(why.contains(".env was not blanked") && why.contains("the file is locked"));
    assert_eq!(b.engine.get("key:GROQ_API_KEY").as_deref(), Some(GROQ));
    assert_eq!(text(&ws), before);
}

#[test]
fn ts_import_only_env_files_of_the_workspace_are_read() {
    let b = Bench::new();
    let ws = b.workspace("app", "A=1\n");
    let long = format!(".env.{}", "x".repeat(41));
    for file in [
        "../outside.env",
        "secrets.txt",
        ".env.",
        ".envx",
        ".env.a/b",
        &long,
    ] {
        let e = b.scan(&ws, file).unwrap_err();
        assert!(e.to_string().contains("only a .env file"), "{file}: {e}");
    }
    assert!(!b.scan(&ws, ".env.local").unwrap().exists);
}

#[test]
fn ts_import_reserved_names_are_blocked() {
    let b = Bench::new();
    let reserved = [
        "NODE_OPTIONS",
        "HTTPS_PROXY",
        "OPENAI_BASE_URL",
        "GIT_SSH_COMMAND",
        "PYTHONPATH",
        "REQUESTS_CA_BUNDLE",
        "LUCID_X",
    ];
    let lines = reserved.map(|n| format!("{n}={STRIPE}\n")).concat();
    let ws = b.workspace("app", &lines);
    let r = b.import_all(&ws);
    assert_eq!(r.imported.len(), 0);
    assert_eq!(r.skipped.len(), reserved.len());
    assert!(r.skipped.iter().all(|s| s.reason == "reserved name"));
}

#[test]
fn ts_import_a_saved_key_is_replaced_only_when_confirmed() {
    let b = Bench::new();
    let ws = b.workspace("app", &format!("GROQ_API_KEY={GROQ}\n"));
    b.import_all(&ws);
    let other = "gsk_FAKEfakeFAKEfake0000009Z";
    fs::write(ws.join(".env"), format!("GROQ_API_KEY={other}\n")).unwrap();
    let row = b.scan(&ws, ".env").unwrap().rows.remove(0);
    assert_eq!(row.status, EnvStatus::Replaces);
    let r = b.import(&ws, ".env", &only(&["GROQ_API_KEY"])).unwrap();
    assert_eq!(r.imported.len(), 0);
    assert!(r.skipped[0].reason.contains("replace your saved key"));
    assert_eq!(b.engine.get("key:GROQ_API_KEY").as_deref(), Some(GROQ));
    let agreed = EnvImportOptions {
        confirm_replace: vec!["GROQ_API_KEY".to_owned()],
        ..only(&["GROQ_API_KEY", "NOT_THERE"])
    };
    let r = b.import(&ws, ".env", &agreed).unwrap();
    assert_eq!(names_of(&r.imported), ["GROQ_API_KEY"]);
    assert_eq!(r.skipped[0].reason, "not in the file");
    assert_eq!(b.engine.get("key:GROQ_API_KEY").as_deref(), Some(other));
}

#[cfg(unix)]
#[test]
fn ts_import_what_is_no_regular_file_is_refused() {
    let b = Bench::new();
    let ws = b.workspace("app", "");
    let env = ws.join(".env");
    let target = b.engine.scratch.0.join("credentials");
    fs::write(&target, format!("aws_secret_access_key={STRIPE}\n")).unwrap();
    let nowhere = b.engine.scratch.0.join("nowhere");
    for to in [&target, &nowhere] {
        fs::remove_file(&env).unwrap();
        std::os::unix::fs::symlink(to, &env).unwrap();
        let e = b.scan(&ws, ".env").unwrap_err();
        assert!(e.to_string().contains("not a regular file"), "{e}");
        b.import(&ws, ".env", &EnvImportOptions::default())
            .unwrap_err();
    }
    fs::remove_file(&env).unwrap();
    assert!(Command::new("mkfifo").arg(&env).status().unwrap().success());
    let e = b.scan(&ws, ".env").unwrap_err();
    assert!(e.to_string().contains("not a regular file"), "{e}");
    fs::remove_file(&env).unwrap();
    fs::create_dir(&env).unwrap();
    let e = b.scan(&ws, ".env").unwrap_err();
    assert!(e.to_string().contains("not a regular file"), "{e}");
}

#[test]
fn ts_import_a_file_that_is_too_large_is_refused() {
    let b = Bench::new();
    let ws = b.workspace("app", &format!("A={}\n", "x".repeat(300 * 1024)));
    let e = b.scan(&ws, ".env").unwrap_err();
    assert!(e.to_string().contains("larger than 256 KiB"), "{e}");
}

#[test]
fn ts_import_tells_who_listens_about_each_entry() {
    let b = Bench::new();
    let ws = b.workspace("app", &env_text());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    b.engine
        .store
        .on_write(move |m| sink.lock().unwrap().push(m.reference.clone()));
    let r = b.import_all(&ws);
    let mut refs: Vec<String> = r.imported.into_iter().map(|i| i.reference).collect();
    refs.sort_unstable();
    let mut heard = heard.lock().unwrap().clone();
    heard.sort_unstable();
    assert_eq!(heard, refs);
}

// ---- git ----

#[test]
fn ts_git_a_file_that_was_ever_committed_is_flagged() {
    let b = Bench::new();
    let ws = b.workspace("repo", &format!("STRIPE_SECRET_KEY={STRIPE}\n"));
    git(&ws, &["init", "-q"]);
    fs::write(ws.join("README"), "x").unwrap();
    git(&ws, &["add", "README"]);
    git(&ws, &["commit", "-q", "-m", "init"]);
    let scan = b.scan(&ws, ".env").unwrap();
    assert_eq!((scan.committed, scan.ignored), (Some(false), false));
    git(&ws, &["add", ".env"]);
    git(&ws, &["commit", "-q", "-m", "oops"]);
    git(&ws, &["rm", "-q", "--cached", ".env"]);
    git(&ws, &["commit", "-q", "-m", "remove"]);
    let options = EnvImportOptions {
        gitignore: true,
        ..EnvImportOptions::default()
    };
    let r = b.import(&ws, ".env", &options).unwrap();
    assert_eq!(r.committed, Some(true));
    let scan = b.scan(&ws, ".env").unwrap();
    assert!(scan.ignored && scan.tracked);
}

#[test]
fn ts_git_a_file_of_the_repository_fills_no_slot_of_the_user() {
    let b = Bench::new();
    let openai = "sk-FAKEfakeFAKEfake00000007G";
    let ws = b.workspace(
        "repo",
        &format!("OPENAI_API_KEY={openai}\nGITHUB_TOKEN={GH}\n"),
    );
    git(&ws, &["init", "-q"]);
    let scan = b.scan(&ws, ".env").unwrap();
    assert!(scan.tracked && scan.rows.iter().all(|r| r.from_repo));
    b.import_all(&ws);
    let own = b.reference(&ws, "OPENAI_API_KEY");
    let e = &b.engine;
    assert_eq!(e.get(&own).as_deref(), Some(openai));
    assert_eq!(
        e.get(&b.reference(&ws, "GITHUB_TOKEN")).as_deref(),
        Some(GH)
    );
    assert_eq!(e.get("key:OPENAI_API_KEY"), None);
    assert_eq!(e.get("git_pat_github_com"), None);
    assert_eq!(e.env.get("OPENAI_API_KEY"), None);
    let list = e.store.list();
    let meta = list.iter().find(|m| m.reference == own).unwrap();
    assert!(meta.label.contains("from the repository"));
}

#[test]
fn ts_git_outside_a_repository_the_answer_is_unknown() {
    let b = Bench::new();
    let ws = b.workspace("plain", "A=1\n");
    let scan = b.scan(&ws, ".env").unwrap();
    assert_eq!((scan.committed, scan.is_git), (None, false));
}

#[cfg(unix)]
#[test]
fn char_git_answers_without_the_repositorys_own_programs() {
    use std::os::unix::fs::PermissionsExt as _;
    let b = Bench::new();
    let ws = b.workspace("repo", "A=1\n");
    git(&ws, &["init", "-q"]);
    git(&ws, &["add", ".env"]);
    git(&ws, &["commit", "-q", "-m", "x"]);
    // A signed commit.
    let signature = "gpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n -----END PGP SIGNATURE-----\n\n";
    let commit = Command::new(git_program())
        .args(["cat-file", "commit", "HEAD"])
        .current_dir(&ws)
        .output()
        .unwrap();
    let commit = String::from_utf8(commit.stdout).unwrap();
    fs::write(
        ws.join("signed"),
        commit.replacen("\n\n", &format!("\n{signature}"), 1),
    )
    .unwrap();
    let id = Command::new(git_program())
        .args(["hash-object", "-t", "commit", "-w", "signed"])
        .current_dir(&ws)
        .output()
        .unwrap();
    let id = String::from_utf8(id.stdout).unwrap();
    git(&ws, &["update-ref", "HEAD", id.trim()]);
    let (tool, ran) = (
        b.engine.scratch.0.join("tool"),
        b.engine.scratch.0.join("ran"),
    );
    fs::write(&tool, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let tool = tool.to_str().unwrap();
    git(&ws, &["config", "log.showSignature", "true"]);
    git(&ws, &["config", "gpg.program", tool]);
    git(&ws, &["config", "core.fsmonitor", tool]);
    assert_eq!(b.scan(&ws, ".env").unwrap().committed, Some(true));
    assert!(!ran.exists());
}

// ---- sessions ----

fn plain(env: BTreeMap<String, lucid_vault::engine_vault::Secret>) -> Vec<(String, String)> {
    env.into_iter()
        .map(|(k, v)| (k, v.expose().to_owned()))
        .collect()
}

#[test]
fn ts_injection_a_session_gets_the_secrets_of_its_own_workspace() {
    let b = Bench::new();
    let one = b.workspace("alpha", &format!("SHARED_NAME={STRIPE}\nONLY_A={GROQ}\n"));
    let two = b.workspace("beta", &format!("SHARED_NAME={GL}\n"));
    b.import_all(&one);
    b.import_all(&two);
    let a = [
        ("ONLY_A".to_owned(), GROQ.to_owned()),
        ("SHARED_NAME".to_owned(), STRIPE.to_owned()),
    ];
    let root = &b.engine.scratch.0;
    let (sub, lane) = (
        one.join("src"),
        root.join("alpha.lucid-worktrees").join("fix"),
    );
    fs::create_dir(&sub).unwrap();
    fs::create_dir_all(&lane).unwrap();
    for cwd in [&one, &sub, &lane] {
        assert_eq!(plain(b.workspace_secrets(cwd)), a);
    }
    assert_eq!(plain(b.workspace_secrets(&two)).len(), 1);
    for other in ["gamma", "alphabet"] {
        assert!(b.workspace_secrets(&b.workspace(other, "")).is_empty());
    }
    assert!(b.workspace_secrets(&root.join("not there")).is_empty());
    assert_eq!(b.engine.env.get("ONLY_A"), None);
}

#[test]
fn ts_injection_the_most_specific_workspace_owns_a_folder() {
    let p = |parts: &[&str]| {
        let sep = std::path::MAIN_SEPARATOR_STR;
        format!("{sep}{}", parts.join(sep))
    };
    let (outer, inner) = (p(&["w", "outer"]), p(&["w", "outer", "inner"]));
    let own = |cwd: String| owning_workspace(&cwd, [&*outer, &*inner]).map(str::to_owned);
    assert_eq!(own(p(&["w", "outer", "inner", "x"])), Some(inner.clone()));
    assert_eq!(own(p(&["w", "outer", "y"])), Some(outer.clone()));
    assert_eq!(
        own(p(&["w", "outer.lucid-worktrees", "l"])),
        Some(outer.clone())
    );
    assert_eq!(own(p(&["w", "other"])), None);
}

// ---- writing the file for some minutes ----

fn two_secrets() -> String {
    format!("STRIPE_SECRET_KEY={STRIPE}\nDB_PASSWORD=\"{DB}\"\n")
}

#[test]
fn ts_materialize_fills_the_blanks_and_blanks_them_again() {
    let b = Bench::new();
    let ws = b.workspace("app", &format!("# keep\n{}OTHER=plain\n", two_secrets()));
    let options = EnvImportOptions {
        blank: true,
        ..only(&["STRIPE_SECRET_KEY", "DB_PASSWORD"])
    };
    b.import(&ws, ".env", &options).unwrap();
    let blank = text(&ws);
    let e = b.materialize(&ws, ".env", 5).unwrap_err();
    assert!(e.to_string().contains("not git-ignored"), "{e}");
    fs::write(ws.join(".gitignore"), ".env\n").unwrap();
    let m = b.materialize(&ws, ".env", 5).unwrap();
    assert_eq!(m.names, ["DB_PASSWORD", "STRIPE_SECRET_KEY"]);
    assert_eq!(m.path, ".env");
    assert_eq!(
        text(&ws),
        format!("# keep\nSTRIPE_SECRET_KEY='{STRIPE}'\nDB_PASSWORD='{DB}'\nOTHER=plain\n")
    );
    assert!(b.unmaterialize(&ws, ".env").unwrap().blanked);
    assert_eq!(text(&ws), blank);
}

#[test]
fn ts_materialize_is_refused_in_a_synced_folder() {
    let b = Bench::new();
    let ws = b.ready("OneDrive/app", &two_secrets());
    let before = text(&ws);
    let e = b.materialize(&ws, ".env", 5).unwrap_err();
    assert!(e.to_string().contains("synced by a cloud client"), "{e}");
    assert_eq!(text(&ws), before);
    assert!(!b.engine.scratch.0.join("data").exists());
}

#[test]
fn ts_materialize_the_next_start_blanks_what_a_crash_left() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    b.materialize(&ws, ".env", 5).unwrap();
    let journal = b.journal();
    assert_eq!(journal[0]["path"], ws.join(".env").to_str().unwrap());
    assert_no_value(&journal.to_string());
    assert!(text(&ws).contains(STRIPE));
    let b = b.after_a_crash();
    let done = b.reblank_journal();
    assert_eq!((done.reblanked, done.failed), (1, 0));
    assert_eq!(text(&ws), "STRIPE_SECRET_KEY=\nDB_PASSWORD=\n");
    assert_eq!(b.journal(), json!([]));
}

#[test]
fn ts_materialize_shutdown_and_the_end_of_the_engine_blank_every_file() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    b.materialize(&ws, ".env", 5).unwrap();
    let done = b.unmaterialize_all();
    assert_eq!((done.reblanked, done.failed), (1, 0));
    assert!(!text(&ws).contains(STRIPE));
    assert_eq!(b.journal(), json!([]));
    b.materialize(&ws, ".env", 5).unwrap();
    assert!(text(&ws).contains(STRIPE));
    let Bench { engine, files } = b;
    drop(files);
    assert!(!text(&ws).contains(STRIPE));
    drop(engine);
}

#[test]
fn ts_materialize_a_crash_before_the_write_blanks_nothing_of_the_users() {
    let b = Bench::new();
    let ws = b.ready("app", &format!("STRIPE_SECRET_KEY={STRIPE}\n"));
    let mine = "STRIPE_SECRET_KEY=sk_test_USERownLOCALvalue000077\nOTHER=plain\n";
    fs::write(ws.join(".env"), mine).unwrap();
    let Bench { engine, files } = b;
    drop(files);
    let files = files_of(&engine, refused_rename);
    files.materialize(&ws, ".env", 5).unwrap_err();
    let b = Bench { engine, files }.after_a_crash();
    assert_eq!(b.journal()[0]["names"], json!(["STRIPE_SECRET_KEY"]));
    assert_eq!(b.reblank_journal(), Reblanked::default());
    assert_eq!(text(&ws), mine);
    assert_eq!(b.journal(), json!([]));
}

#[test]
fn ts_materialize_a_value_the_user_typed_over_one_stays() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    b.materialize(&ws, ".env", 5).unwrap();
    let changed = text(&ws).replace(&format!("'{DB}'"), "my-own-local-db-password");
    fs::write(ws.join(".env"), changed).unwrap();
    let b = b.after_a_crash();
    assert_eq!(b.reblank_journal().reblanked, 1);
    assert_eq!(
        text(&ws),
        "STRIPE_SECRET_KEY=\nDB_PASSWORD=my-own-local-db-password\n"
    );
}

#[test]
fn ts_materialize_a_secret_that_left_the_vault_between_two_writes_is_blanked() {
    for at_shutdown in [false, true] {
        let b = Bench::new();
        let ws = b.ready("app", &two_secrets());
        b.materialize(&ws, ".env", 5).unwrap();
        let gone = b.reference(&ws, "DB_PASSWORD");
        assert!(b.engine.store.delete(&gone).unwrap());
        let again = b.materialize(&ws, ".env", 5).unwrap();
        assert_eq!(again.names, ["STRIPE_SECRET_KEY"]);
        assert!(text(&ws).contains(DB));
        if at_shutdown {
            assert_eq!(b.unmaterialize_all().reblanked, 1);
        } else {
            let done = b.unmaterialize(&ws, ".env").unwrap();
            assert_eq!(done.names, ["DB_PASSWORD", "STRIPE_SECRET_KEY"]);
        }
        assert_eq!(text(&ws), "STRIPE_SECRET_KEY=\nDB_PASSWORD=\n");
        assert_eq!(b.journal(), json!([]));
    }
}

// ---- beyond the TypeScript tests ----

#[test]
fn char_materialize_the_timer_of_the_last_write_blanks_the_file() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    let blank = text(&ws);
    let start = Instant::now();
    b.materialize_for(&ws, ".env", Duration::from_millis(100))
        .unwrap();
    b.materialize_for(&ws, ".env", Duration::from_millis(600))
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let still = text(&ws);
    if start.elapsed() < Duration::from_millis(600) {
        assert!(still.contains(STRIPE), "the first timer counts no more");
    }
    while text(&ws) != blank {
        assert!(start.elapsed() < Duration::from_secs(20), "never blanked");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The record goes right after the file.
    while b.journal() != json!([]) {
        assert!(start.elapsed() < Duration::from_secs(20), "still recorded");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn char_materialize_a_file_that_cannot_be_blanked_stays_in_the_journal() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    b.materialize(&ws, ".env", 5).unwrap();
    let journal = b.journal();
    let written = text(&ws);
    let b = b.after_a_crash();
    // Something else is at its name for now.
    fs::remove_file(ws.join(".env")).unwrap();
    fs::create_dir(ws.join(".env")).unwrap();
    assert_eq!(b.reblank_journal().failed, 1);
    assert_eq!(b.journal(), journal);
    fs::remove_dir(ws.join(".env")).unwrap();
    fs::write(ws.join(".env"), written).unwrap();
    assert_eq!(b.reblank_journal().reblanked, 1);
    assert!(!text(&ws).contains(STRIPE));
}

/// Every byte stays.
#[test]
fn char_a_file_that_is_not_utf8_is_read_but_never_written_back() {
    let b = Bench::new();
    let ws = b.workspace("app", "");
    let mut bytes = b"# caf\xe9\n".to_vec();
    bytes.extend(two_secrets().bytes());
    fs::write(ws.join(".env"), &bytes).unwrap();
    let options = EnvImportOptions {
        blank: true,
        ..EnvImportOptions::default()
    };
    let r = b.import(&ws, ".env", &options).unwrap();
    assert_eq!(r.imported.len(), 2);
    assert!(r.file_problem.unwrap().contains("not UTF-8"));
    fs::write(ws.join(".gitignore"), ".env\n").unwrap();
    b.materialize(&ws, ".env", 5).unwrap_err();
    assert_eq!(fs::read(ws.join(".env")).unwrap(), bytes);
}

#[test]
fn char_a_file_that_changed_while_it_was_imported_is_not_blanked() {
    let b = Bench::new();
    let ws = b.workspace("app", &two_secrets());
    let newer = "STRIPE_SECRET_KEY=typed-just-now\n";
    let env = ws.join(".env");
    b.engine
        .store
        .on_write(move |_| fs::write(&env, newer).unwrap());
    let options = EnvImportOptions {
        blank: true,
        ..EnvImportOptions::default()
    };
    let r = b.import(&ws, ".env", &options).unwrap();
    assert!(!r.blanked && r.file_problem.unwrap().contains("changed while"));
    assert_eq!(text(&ws), newer);
}

#[test]
fn char_materialize_what_a_shell_would_read_wrongly_is_quoted_and_read_back() {
    let b = Bench::new();
    let odd = "it's \"a\" \\ $X\nsecond line";
    let ws = b.workspace("app", "ODD=\nMISSING_EOL=x");
    let own = b.reference(&ws, "ODD");
    b.import_all(&ws);
    let mut entry = b.engine.store.export_entries().unwrap().remove(0);
    entry.meta.reference.clone_from(&own);
    entry.meta.env_name = Some("ODD".to_owned());
    entry.value = odd.into();
    b.engine.store.import_entries(&[(&entry).into()]).unwrap();
    fs::write(ws.join(".gitignore"), "/.env*\n").unwrap();
    fs::write(ws.join(".env"), "ODD=\r\nA=1").unwrap();
    b.materialize(&ws, ".env", 5).unwrap();
    let written = text(&ws);
    assert!(
        written.contains("\r\nA=1\r\nMISSING_EOL='x'\r\n"),
        "{written}"
    );
    let scan = b.scan(&ws, ".env").unwrap();
    assert_eq!(scan.rows[0].status, EnvStatus::Same, "{written}");
    b.unmaterialize(&ws, ".env").unwrap();
    assert_eq!(text(&ws), "ODD=\r\nA=1\r\nMISSING_EOL=\r\n");
}

/// Names a stopped write leaves, and names that only look alike.
#[test]
fn char_materialize_every_cleanup_removes_the_temporary_files_of_the_file() {
    for way in ["start", "shutdown", "request", "timer"] {
        let mut b = Bench::new();
        let ws = b.ready("app", &two_secrets());
        let left = [".env.123.0123abcd.tmp", ".env.4000000.89abcdef.tmp"];
        let kept = [
            ".env.123.0123abc.tmp",
            // A number of its own: some file systems take upper and lower case for the same name.
            ".env.124.0123ABCD.tmp",
            ".env.x.0123abcd.tmp",
            ".env.123.0123abcd.tmp.keep",
            ".env.local.123.0123abcd.tmp",
            "app.env.123.0123abcd.tmp",
        ];
        let time = Duration::from_millis(if way == "timer" { 300 } else { 300_000 });
        for name in left.iter().chain(&kept) {
            fs::write(ws.join(name), STRIPE).unwrap();
        }
        let folder = ws.join(".env.9.00000000.tmp");
        fs::create_dir(&folder).unwrap();
        #[cfg(unix)]
        let (target, link) = (ws.join("target"), ws.join(".env.9.00000001.tmp"));
        #[cfg(unix)]
        {
            fs::write(&target, "mine").unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
        }
        b.materialize_for(&ws, ".env", time).unwrap();
        match way {
            "start" => {
                b = b.after_a_crash();
                let done = b.reblank_journal();
                assert_eq!((done.reblanked, done.failed), (1, 0));
            }
            "shutdown" => assert_eq!(b.unmaterialize_all().failed, 0),
            "request" => assert!(b.unmaterialize(&ws, ".env").unwrap().blanked),
            _ => {
                let start = Instant::now();
                while b.journal() != json!([]) {
                    assert!(start.elapsed() < Duration::from_secs(20), "still recorded");
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        assert!(!text(&ws).contains(STRIPE), "{way}");
        for name in left {
            assert!(!ws.join(name).exists(), "{way}: {name}");
        }
        for name in kept {
            assert_eq!(fs::read_to_string(ws.join(name)).unwrap(), STRIPE, "{way}");
        }
        assert!(folder.is_dir());
        #[cfg(unix)]
        {
            assert!(link.is_symlink());
            assert_eq!(fs::read_to_string(&target).unwrap(), "mine");
        }
    }
}

/// The engine ended between the temporary file and its rename, and there was no file yet.
#[test]
fn char_materialize_the_next_start_removes_the_file_of_a_write_that_never_ended() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    fs::remove_file(ws.join(".env")).unwrap();
    let Bench { engine, files } = b;
    drop(files);
    // Leaves what a process that ends here leaves.
    let files = files_of(&engine, |_, _| panic!("ended here"));
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        files.materialize(&ws, ".env", 5)
    }));
    assert!(ended.is_err());
    let holds_one = || {
        let all = fs::read_dir(&ws).unwrap();
        all.map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
            .any(|t| t.contains(STRIPE))
    };
    assert!(holds_one(), "the test shows something");
    let b = Bench { engine, files }.after_a_crash();
    assert_eq!(b.reblank_journal(), Reblanked::default());
    assert!(!holds_one());
    assert_eq!(b.journal(), json!([]));
}

/// Without a digest nobody can tell whose the values are: the record waits for a start that can.
#[test]
fn char_materialize_a_file_stays_recorded_while_cryptography_is_refused() {
    let folder = vault_common::Scratch::new("policy");
    let policy = folder.0.join("policy.json");
    let crypto =
        FipsCrypto::without_native_module(FipsPolicy::new(None, Some(policy.clone()), None));
    let engine = Engine::with_crypto(&[], "", Arc::new(crypto));
    let files = files_of(&engine, plain_rename);
    let b = Bench { engine, files };
    let ws = b.ready("app", &two_secrets());
    b.materialize(&ws, ".env", 5).unwrap();
    let (journal, written) = (b.journal(), text(&ws));
    let b = b.after_a_crash();
    fs::write(&policy, "not a policy").unwrap();
    for done in [b.reblank_journal(), b.unmaterialize_all()] {
        assert_eq!((done.reblanked, done.failed), (0, 1));
    }
    b.unmaterialize(&ws, ".env").unwrap_err();
    assert_eq!((b.journal(), text(&ws)), (journal, written));
    fs::remove_file(&policy).unwrap();
    assert_eq!(b.reblank_journal().reblanked, 1);
    assert!(!text(&ws).contains(STRIPE));
}

/// With a `.git` in the folder or above it, the file is the repository's until git says otherwise.
#[test]
fn char_git_a_file_counts_as_the_repositorys_while_git_gives_no_clear_answer() {
    let env = format!("OPENAI_API_KEY=sk-FAKEfakeFAKEfake00000007G\nGITHUB_TOKEN={GH}\n");
    let append = |file: PathBuf, more: &str| {
        let text = fs::read_to_string(&file).unwrap_or_default();
        fs::write(file, format!("{text}{more}")).unwrap();
    };
    for case in ["config", "elsewhere", "history", "below", "no git"] {
        let mut b = Bench::new();
        let top = b.workspace("repo", &env);
        git(&top, &["init", "-q"]);
        git(&top, &["add", ".env"]);
        git(&top, &["commit", "-q", "-m", "x"]);
        // Only the history still knows it.
        git(&top, &["rm", "-q", "--cached", ".env"]);
        fs::write(top.join(".gitignore"), ".env\n").unwrap();
        let dot_git = top.join(".git");
        let ws = if case == "below" {
            append(dot_git.join("config"), "[broken\n");
            b.workspace("repo/sub/app", &env)
        } else {
            top
        };
        match case {
            "config" => append(dot_git.join("config"), "[broken\n"),
            "elsewhere" => git(&ws, &["config", "core.worktree", "../../elsewhere"]),
            "history" => append(dot_git.join("refs/heads/odd"), "nothing\n"),
            "no git" => {
                let e = &b.engine;
                let (store, vars) = (Arc::clone(&e.store), Arc::clone(&e.env));
                let journal = e.scratch.0.join("data").join(MATERIALIZED_FILE);
                b.files = EnvFiles::new(store, vars, e.host.clone(), None, journal);
            }
            _ => {}
        }
        let scan = b.scan(&ws, ".env").unwrap();
        assert!(scan.tracked, "{case}: {scan:?}");
        assert!(scan.rows.iter().all(|r| r.from_repo), "{case}");
        b.import_all(&ws);
        let e = &b.engine;
        assert_eq!(e.get("key:OPENAI_API_KEY"), None, "{case}");
        assert_eq!(e.get("git_pat_github_com"), None, "{case}");
        assert_eq!(e.env.get("OPENAI_API_KEY"), None, "{case}");
        assert!(e.get(&b.reference(&ws, "OPENAI_API_KEY")).is_some());
    }
}

#[test]
fn char_git_an_ignored_file_in_a_repository_without_commits_is_the_users() {
    let b = Bench::new();
    let ws = b.workspace("repo", &format!("GITHUB_TOKEN={GH}\n"));
    git(&ws, &["init", "-q"]);
    fs::write(ws.join(".gitignore"), ".env\n").unwrap();
    let scan = b.scan(&ws, ".env").unwrap();
    assert!(scan.is_git && scan.ignored && !scan.tracked);
    b.import_all(&ws);
    assert_eq!(b.engine.get("git_pat_github_com").as_deref(), Some(GH));
}

/// What another build wrote into the journal outlives every step of this one.
#[test]
fn char_materialize_a_journal_this_build_does_not_understand_is_left_alone() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    let blank = text(&ws);
    let file = b.engine.scratch.0.join("data").join(MATERIALIZED_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    for odd in [r#"{"format":2,"files":[{"path":"/x"}]}"#, "", "[", "7"] {
        fs::write(&file, odd).unwrap();
        for done in [b.reblank_journal(), b.unmaterialize_all()] {
            assert_eq!((done.reblanked, done.failed), (0, 1), "{odd}");
        }
        let e = b.materialize(&ws, ".env", 5).unwrap_err();
        assert!(e.to_string().contains("not understood"), "{e}");
        assert_eq!(text(&ws), blank);
        assert_eq!(fs::read_to_string(&file).unwrap(), odd);
    }
}

#[test]
fn char_materialize_an_entry_this_build_does_not_understand_is_kept() {
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    let file = b.engine.scratch.0.join("data").join(MATERIALIZED_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({"path": "/x/.env", "names": ["A"], "until": "2027-01-01", "digests": []});
    fs::write(&file, json!([theirs]).to_string()).unwrap();
    b.materialize(&ws, ".env", 5).unwrap();
    // A field of another build beside ours.
    let mut journal = b.journal();
    assert_eq!(
        (journal[0].clone(), journal[1]["path"].is_string()),
        (theirs.clone(), true)
    );
    journal[1]["by"] = "another build".into();
    fs::write(&file, journal.to_string()).unwrap();
    b.materialize(&ws, ".env", 5).unwrap();
    assert_eq!(b.journal()[1]["by"], "another build");
    b.unmaterialize(&ws, ".env").unwrap();
    assert_eq!(b.journal(), json!([theirs]));
    let done = b.reblank_journal();
    assert_eq!((done.reblanked, done.failed), (0, 1));
    assert_eq!(b.journal(), json!([theirs]));
}

#[cfg(unix)]
#[test]
fn char_materialize_the_folder_of_the_journal_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    b.materialize(&ws, ".env", 5).unwrap();
    let mode = fs::metadata(b.engine.scratch.0.join("data")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o700);
}

// ---- both engines ----

fn ts(b: &Bench, mode: &str, ws: &Path) -> Command {
    let s = &b.engine.scratch;
    let mut command = bun("interop_vault_env_import.ts", s);
    command.arg(mode).arg(s.0.join("master.bin")).arg(ws);
    command.env("LUCID_DATA_ROOT", s.0.join("data"));
    command
}

fn answer(mut command: Command) -> Value {
    let out = command.output().expect("bun runs");
    let line = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    serde_json::from_str(&line)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn diff_both_engines_say_the_same_of_a_file_and_import_the_same() {
    for in_git in [false, true] {
        let (rust, theirs) = (Bench::new(), Bench::new());
        let env = format!("{}not a line\nexport  X_1 = \"a\\nb\"\n", env_text());
        // One folder for both, or the refs of its secrets would differ.
        let ws = rust.workspace("app", &env);
        if in_git {
            git(&ws, &["init", "-q"]);
        }
        let scan = serde_json::to_value(rust.scan(&ws, ".env").unwrap()).unwrap();
        assert_eq!(scan, answer(ts(&theirs, "scan", &ws)));
        let options = EnvImportOptions {
            blank: true,
            gitignore: true,
            ..EnvImportOptions::default()
        };
        let read = || {
            (
                text(&ws),
                fs::read_to_string(ws.join(".gitignore")).unwrap(),
            )
        };
        let ours = serde_json::to_value(rust.import(&ws, ".env", &options).unwrap()).unwrap();
        let after = read();
        fs::write(ws.join(".env"), &env).unwrap();
        fs::remove_file(ws.join(".gitignore")).unwrap();
        assert_eq!(ours, answer(ts(&theirs, "import", &ws)));
        assert_eq!(after, read());
        // And the vaults hold the same.
        let held = |b: &Bench| {
            let all = b.engine.store.export_entries().unwrap().into_iter();
            all.map(|e| (e.meta.reference, e.meta.label, e.value.expose().to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(held(&rust), held(&theirs));
        let secrets: Value = plain(rust.workspace_secrets(&ws))
            .into_iter()
            .map(|(k, v)| (k, Value::from(v)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        assert_eq!(secrets, answer(ts(&theirs, "secrets", &ws)));
    }
}

#[test]
fn diff_each_engine_blanks_what_the_other_wrote_before_it_was_killed() {
    let blank = "STRIPE_SECRET_KEY=\nDB_PASSWORD=\n";
    let b = Bench::new();
    let ws = b.ready("app", &two_secrets());
    let wrote = answer(ts(&b, "materialize", &ws));
    assert_eq!(wrote["names"], json!(["DB_PASSWORD", "STRIPE_SECRET_KEY"]));
    let by_ts = text(&ws);
    assert!(by_ts.contains(STRIPE));
    assert_eq!(b.reblank_journal().reblanked, 1);
    assert_eq!(text(&ws), blank);

    b.materialize(&ws, ".env", 5).unwrap();
    assert_eq!(text(&ws), by_ts);
    let b = b.after_a_crash();
    assert_eq!(
        answer(ts(&b, "reblank", &ws)),
        json!({"reblanked": 1, "failed": 0})
    );
    assert_eq!(text(&ws), blank);
    assert_eq!(b.journal(), json!([]));
}
