// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A mode that is not ported yet runs the TypeScript launcher: `<bun> <flags> <repo>/harness/launcher/lucid_acp.ts
//! <argv>`, with this program's terminal, environment (without `BUN_OPTIONS`) and working folder. Its exit code
//! is this program's.
//!
//! The launcher starts in the user's project, so Bun gets the flags of `bunFlags` in `desktop/omp_bin.ts`: it reads
//! none of that folder's `bunfig.toml`, dotenv files and `tsconfig.json`. The two empty files the flags name are the
//! ones beside `harness/omp/omp_bun`, which names them the same way.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;

use lucid_base::open_files::give_back;
use lucid_base::repo_root::join_path;

use crate::repo::{Env, is_rust_package, launcher_bun, process_env, repo_root};

/// The exit code when the child cannot be started.
pub const CANNOT_START: i32 = 127;

/// Why a package of the Rust app runs none of these modes: it holds no TypeScript launcher.
const NOT_IN_PACKAGE: &str =
    "`herd`, `kb`, `agent-firewall` and `browser-relay` are not in this package of LUCID yet";

/// Bun's flags for a LUCID script that starts in the user's folder.
pub fn bun_flags(repo: &str) -> [String; 3] {
    let own = |f: &str| join_path(&[repo, "harness", "omp", f]);
    [
        format!("--config={}", own("empty_bunfig.toml")),
        "--no-env-file".to_owned(),
        format!("--tsconfig-override={}", own("empty_tsconfig.json")),
    ]
}

/// The command that runs the TypeScript launcher, without the user's arguments: Bun, its flags, the script.
///
/// # Errors
/// The reason nothing is started, for the user: `repo` is not an absolute path, no Bun, or a file of
/// LUCID's own that the start needs is not on disk.
pub fn command(env: &Env, repo: &str) -> Result<Vec<String>, String> {
    // A relative folder would be looked up in the working folder, which is the user's project.
    if !Path::new(repo).is_absolute() {
        return Err(format!(
            "LUCID's folder {repo} is not an absolute path. Install LUCID again: your settings and sessions stay"
        ));
    }
    let bun = launcher_bun(env, repo).map_err(|e| e.to_string())?;
    let flags = bun_flags(repo);
    let launcher = join_path(&[repo, "harness", "launcher", "lucid_acp.ts"]);
    let needed = [
        launcher.clone(),
        join_path(&[repo, "harness", "omp", "empty_bunfig.toml"]),
        join_path(&[repo, "harness", "omp", "empty_tsconfig.json"]),
    ];
    if let Some(missing) = needed.iter().find(|f| !Path::new(f).is_file()) {
        return Err(format!(
            "LUCID's file {missing} is missing. Install LUCID again: your settings and sessions stay"
        ));
    }
    Ok(std::iter::once(bun)
        .chain(flags)
        .chain([launcher])
        .collect())
}

/// Run the TypeScript launcher with `argv` and return its exit code: 1 with a line on `err` when nothing
/// can be started, [`CANNOT_START`] when Bun does not start, 128 plus the signal when a signal ended it.
pub fn run(argv: &[OsString], err: &mut dyn Write) -> i32 {
    let found = repo_root().and_then(|repo| {
        if is_rust_package(repo) {
            return Err(NOT_IN_PACKAGE.to_owned());
        }
        command(&process_env(), repo)
    });
    let head = match found {
        Ok(head) => head,
        Err(why) => return refuse(err, &format!("lucid: {why}.\n"), 1),
    };
    let mut cmd = Command::new(&head[0]);
    give_back(&mut cmd);
    // Bun reads flags from BUN_OPTIONS as well: one from outside is not passed on (`startEnv` in
    // `desktop/start_folder.ts`).
    cmd.args(&head[1..]).args(argv).env_remove("BUN_OPTIONS");
    match wait(cmd) {
        Ok(code) => code,
        Err(e) => refuse(
            err,
            &format!("lucid: failed to launch {}: {e}\n", head[0]),
            CANNOT_START,
        ),
    }
}

fn refuse(err: &mut dyn Write, line: &str, code: i32) -> i32 {
    // A closed stderr does not change the exit code.
    let _ = err.write_all(line.as_bytes());
    code
}

/// True when this program was started with `signal` set to be ignored (`nohup`, a background job of a
/// script).
#[cfg(unix)]
fn ignored(signal: libc::c_int) -> bool {
    let mut now = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: without a new action sigaction changes nothing, and `now` is room for the one in force.
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), now.as_mut_ptr()) };
    // SAFETY: all zero bytes are a valid sigaction, and a call that returned 0 filled it in.
    let now = unsafe { now.assume_init() };
    read == 0 && now.sa_sigaction == libc::SIG_IGN
}

/// The next arrival of a signal this program listens for; never, for one it leaves alone.
#[cfg(unix)]
async fn arrival(listener: &mut Option<tokio::signal::unix::Signal>) {
    match listener {
        Some(listener) => {
            listener.recv().await;
        }
        None => std::future::pending().await,
    }
}

/// Start `cmd`, pass SIGTERM and SIGHUP on to it and wait for its end. A signal that was set to be ignored
/// when this program started stays ignored, here and in the child. SIGINT is passed on only when stdin is
/// not a terminal: at a terminal Ctrl-C reaches the child by itself, and this program stays to report the
/// child's exit code.
#[cfg(unix)]
fn wait(cmd: Command) -> io::Result<i32> {
    use std::io::IsTerminal;
    use std::os::unix::process::ExitStatusExt;

    use rustix::process::{Pid, Signal, kill_process};
    use tokio::signal::unix::{SignalKind, signal};

    let listen = |kind: SignalKind| {
        (!ignored(kind.as_raw_value()))
            .then(|| signal(kind))
            .transpose()
    };
    let int_from_a_sender = !io::stdin().is_terminal();
    let pass = |child: &tokio::process::Child, sig: Signal| {
        let pid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        if let Some(pid) = pid {
            // It ended in between: its exit code is read on the next turn.
            let _ = kill_process(pid, sig);
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?;
    runtime.block_on(async {
        let mut term = listen(SignalKind::terminate())?;
        let mut hup = listen(SignalKind::hangup())?;
        let mut int = listen(SignalKind::interrupt())?;
        let mut child = tokio::process::Command::from(cmd).spawn()?;
        loop {
            tokio::select! {
                status = child.wait() => {
                    let status = status?;
                    return Ok(status.code().or_else(|| status.signal().map(|s| 128 + s)).unwrap_or(1));
                }
                () = arrival(&mut term) => pass(&child, Signal::TERM),
                () = arrival(&mut hup) => pass(&child, Signal::HUP),
                () = arrival(&mut int) => {
                    if int_from_a_sender {
                        pass(&child, Signal::INT);
                    }
                }
            }
        }
    })
}

#[cfg(not(unix))]
fn wait(mut cmd: Command) -> io::Result<i32> {
    Ok(cmd.status()?.code().unwrap_or(1))
}

// The paths and the PATH separator of these tests are those of Linux and macOS.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::repo::{NoBun, repo_root};

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn the_command_is_bun_its_flags_and_the_launcher() {
        let repo = repo_root().expect("repo root");
        let cmd = command(&env(&[("LUCID_BUN_BIN", "/opt/lucid/bun")]), repo).expect("command");
        let slashed: Vec<String> = cmd.iter().map(|a| a.replace('\\', "/")).collect();
        let repo = repo.replace('\\', "/");
        assert_eq!(
            slashed,
            [
                "/opt/lucid/bun".to_owned(),
                format!("--config={repo}/harness/omp/empty_bunfig.toml"),
                "--no-env-file".to_owned(),
                format!("--tsconfig-override={repo}/harness/omp/empty_tsconfig.json"),
                format!("{repo}/harness/launcher/lucid_acp.ts"),
            ]
        );
    }

    #[test]
    fn nothing_is_started_without_bun_or_without_lucids_files() {
        // A folder that is not there, with no Bun of an install beside it. The checkout may have one.
        let nowhere = std::env::temp_dir()
            .join("lucid-cli-no-repo/repo")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            command(&Env::new(), &nowhere),
            Err(NoBun::NotFound.to_string())
        );
        let why = command(&env(&[("LUCID_BUN_BIN", "/opt/lucid/bun")]), &nowhere)
            .expect_err("a folder without LUCID's files");
        assert!(
            why.starts_with("LUCID's file ") && why.contains("lucid_acp.ts is missing"),
            "{why}"
        );
    }

    #[test]
    fn a_relative_repo_folder_is_never_looked_up_in_the_working_folder() {
        // From the folder these tests run in, this path leads to a checkout with every file the start needs.
        let relative = "../../..";
        assert!(
            Path::new(relative)
                .join("harness/launcher/lucid_acp.ts")
                .is_file()
        );
        let why = command(&env(&[("LUCID_BUN_BIN", "/opt/lucid/bun")]), relative)
            .expect_err("a relative folder");
        assert_eq!(
            why,
            "LUCID's folder ../../.. is not an absolute path. Install LUCID again: your settings and sessions stay"
        );
    }
}
