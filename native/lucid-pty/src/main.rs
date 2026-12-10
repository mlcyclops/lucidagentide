// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! lucid-pty (P-TERM.1, ADR-0800): one terminal session for the engine.
//!
//!   lucid-pty --version
//!   lucid-pty run --cwd <dir> [--cols <n>] [--rows <n>] -- <program> [args...]
//!
//! `run` opens a pseudo terminal (ConPTY on Windows, openpty elsewhere), starts `<program>` in it in `<dir>` with
//! this process's own environment, and speaks the frames in frame.rs: input and resizes arrive on stdin, output and
//! the exit code leave on stdout. Closing stdin (the engine went away) or a `K` frame ends the program, so a
//! terminal never outlives its engine. Policy (which folder, which program, which environment) is the engine's:
//! this binary checks only the shape of what it is told.

mod frame;
mod tree;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[allow(unused_imports)] // trait-object methods; the import keeps supertrait calls resolvable on every toolchain
use portable_pty::{Child, ChildKiller};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

use frame::Msg;

#[derive(Debug)]
struct Args {
    cwd: OsString,
    cols: u16,
    rows: u16,
    program: OsString,
    args: Vec<OsString>,
}

fn number(v: Option<OsString>, name: &str) -> Result<u16, String> {
    let v = v.ok_or(format!("{name} needs a number"))?;
    let n = v.to_str().and_then(|s| s.parse::<u16>().ok()).ok_or(format!("{name} needs a number"))?;
    frame::dim(n).ok_or(format!("{name} must be {} to {}", frame::MIN_DIM, frame::MAX_DIM))
}

/// The arguments after `run`.
fn parse(mut it: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut cwd = None;
    let (mut cols, mut rows) = (80u16, 24u16);
    loop {
        let a = it.next().ok_or("missing `-- <program>`")?;
        match a.to_str().unwrap_or("") {
            "--cwd" => cwd = Some(it.next().ok_or("--cwd needs a folder")?),
            "--cols" => cols = number(it.next(), "--cols")?,
            "--rows" => rows = number(it.next(), "--rows")?,
            "--" => break,
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let program = it.next().ok_or("missing the program after `--`")?;
    if program.is_empty() {
        return Err("the program is empty".into());
    }
    let cwd = cwd.ok_or("--cwd is required")?;
    Ok(Args { cwd, cols, rows, program, args: it.collect() })
}

/// One frame to the engine, whole, then flushed. False once the engine stopped reading.
fn send(out: &Mutex<io::Stdout>, kind: u8, payload: &[u8]) -> bool {
    let Ok(out) = out.lock() else { return false };
    let mut lock = out.lock();
    lock.write_all(&frame::encode(kind, payload)).and_then(|_| lock.flush()).is_ok()
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
}

/// The command for `a.program` and its arguments.
///
/// On Unix portable-pty sets SHELL on every program it starts (its own lookup, after the environment is cleared), so a
/// SHELL the engine left out would reach the program anyway. When this process has no SHELL, the program is started
/// through `/usr/bin/env -u SHELL`, which removes it and execs the program in the same process. The program is looked
/// up on this process's PATH first, so one that does not exist is still a start error, not env's exit 127.
#[cfg(unix)]
fn command_for(a: &Args) -> Result<CommandBuilder, String> {
    if std::env::var_os("SHELL").is_some() {
        let mut cmd = CommandBuilder::new(&a.program);
        cmd.args(&a.args);
        return Ok(cmd);
    }
    let program = resolve(&a.program, std::path::Path::new(&a.cwd))
        .ok_or_else(|| format!("could not start {}: not found or not executable", a.program.to_string_lossy()))?;
    let mut cmd = CommandBuilder::new("/usr/bin/env");
    cmd.arg("-u");
    cmd.arg("SHELL");
    cmd.arg(program);
    cmd.args(&a.args);
    Ok(cmd)
}

#[cfg(not(unix))]
fn command_for(a: &Args) -> Result<CommandBuilder, String> {
    let mut cmd = CommandBuilder::new(&a.program);
    cmd.args(&a.args);
    Ok(cmd)
}

/// `program` as execvp finds it: a name with a slash is taken as it is (relative to `cwd`), any other name is searched
/// on this process's PATH. Only an existing, executable regular file counts.
#[cfg(unix)]
fn resolve(program: &std::ffi::OsStr, cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |p: &std::path::Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let name = std::path::Path::new(program);
    if program.as_encoded_bytes().contains(&b'/') {
        let path = if name.is_absolute() { name.to_path_buf() } else { cwd.join(name) };
        return runnable(&path).then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| runnable(p))
}

/// Run the session to its end; the program's exit code.
fn run(a: Args, out: &Arc<Mutex<io::Stdout>>) -> Result<u32, String> {
    // Before the pseudo terminal and the program exist, so both (and all the program starts) belong to the tree.
    let tree = Arc::new(tree::Tree::open());
    let pair = native_pty_system().openpty(size(a.cols, a.rows)).map_err(|e| format!("could not open a pseudo terminal: {e}"))?;
    let mut cmd = command_for(&a)?;
    // Exactly this process's environment (the engine's scrubbed or allowlisted one), nothing more. portable-pty's
    // base environment re-reads the system and user environment from the Windows registry over it (and adds SHELL on
    // Unix), which would hand back a provider key or token the engine removed and replace the PATH it chose
    // (P-TERM.2, ADR-0801).
    cmd.env_clear();
    for (k, v) in std::env::vars_os() {
        cmd.env(k, v);
    }
    cmd.cwd(&a.cwd);
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| format!("could not start {}: {e}", a.program.to_string_lossy()))?;
    // The program holds the only other end now; on POSIX the reader sees the end of output once it exits.
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| format!("could not read the terminal: {e}"))?;
    let mut writer = pair.master.take_writer().map_err(|e| format!("could not write to the terminal: {e}"))?;
    let master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>> = Arc::new(Mutex::new(Some(pair.master)));
    let mut killer = child.clone_killer();
    let pid = child.process_id().unwrap_or(0);
    tree.adopt(pid);
    send(out, frame::STARTED, &pid.to_le_bytes());

    // Output: the program's bytes, as they come, until the terminal closes.
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let out_r = Arc::clone(out);
    thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if !send(&out_r, frame::OUTPUT, &buf[..n]) {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = done_tx.send(());
    });

    // Input: keys and resizes until `K`, stdin closing, or a frame no engine sends; each of those ends the program.
    let master_in = Arc::clone(&master);
    let tree_in = Arc::clone(&tree);
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut dec = frame::Decoder::default();
        let mut buf = vec![0u8; 64 * 1024];
        'read: loop {
            let n = match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            dec.push(&buf[..n]);
            loop {
                match dec.next() {
                    Ok(Some(Msg::Input(bytes))) => {
                        if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                            break 'read;
                        }
                    }
                    Ok(Some(Msg::Resize { cols, rows })) => {
                        if let Ok(m) = master_in.lock() {
                            if let Some(m) = m.as_ref() {
                                let _ = m.resize(size(cols, rows));
                            }
                        }
                    }
                    Ok(Some(Msg::Kill)) | Err(_) => break 'read,
                    Ok(None) => break,
                }
            }
        }
        // The whole tree, not only the program: a .cmd shim's cmd.exe has the real CLI as its child (ADR-0801).
        tree_in.kill(pid);
        let _ = killer.kill();
    });

    let status = child.wait().map_err(|e| format!("waiting for the program failed: {e}"))?;
    // ConPTY keeps its output open until the pseudo console closes, so on Windows the reader never ends by itself:
    // give it a moment to drain, then close the console. Elsewhere the reader ends once the last byte is read,
    // unless a background job still holds the terminal; it is closed after a short wait either way.
    let drain = Duration::from_millis(if cfg!(windows) { 300 } else { 1500 });
    if done_rx.recv_timeout(drain).is_err() {
        if let Ok(mut m) = master.lock() {
            m.take();
        }
        let _ = done_rx.recv_timeout(Duration::from_millis(1500));
    }
    Ok(status.exit_code())
}

fn main() -> ExitCode {
    let mut argv = std::env::args_os().skip(1);
    let first = argv.next();
    match first.as_ref().and_then(|a| a.to_str()) {
        Some("--version") => {
            println!("lucid-pty {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("run") => {
            let out = Arc::new(Mutex::new(io::stdout()));
            let result = parse(argv).and_then(|a| run(a, &out));
            match result {
                Ok(code) => {
                    send(&out, frame::EXIT, &code.to_le_bytes());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    send(&out, frame::ERROR, e.as_bytes());
                    eprintln!("lucid-pty: {e}");
                    ExitCode::from(1)
                }
            }
        }
        _ => {
            eprintln!("usage: lucid-pty run --cwd <dir> [--cols <n>] [--rows <n>] -- <program> [args...]");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> impl Iterator<Item = OsString> {
        v.iter().map(OsString::from).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn parses_a_run_line() {
        let a = parse(args(&["--cwd", "/w", "--cols", "120", "--rows", "30", "--", "sh", "-l"])).unwrap();
        assert_eq!(a.cwd, OsString::from("/w"));
        assert_eq!((a.cols, a.rows), (120, 30));
        assert_eq!(a.program, OsString::from("sh"));
        assert_eq!(a.args, vec![OsString::from("-l")]);
        // Everything after `--` is the program's, even what looks like our own flags.
        let b = parse(args(&["--cwd", "/w", "--", "prog", "--cwd", "x"])).unwrap();
        assert_eq!((b.cols, b.rows), (80, 24));
        assert_eq!(b.args, vec![OsString::from("--cwd"), OsString::from("x")]);
    }

    #[test]
    fn refuses_what_the_engine_never_sends() {
        for bad in [
            vec!["--", "sh"],                                  // no --cwd
            vec!["--cwd", "/w"],                               // no program
            vec!["--cwd", "/w", "--"],                         // no program after --
            vec!["--cwd", "/w", "--", ""],                     // empty program
            vec!["--cwd", "/w", "--cols", "0", "--", "sh"],    // too small
            vec!["--cwd", "/w", "--rows", "abc", "--", "sh"],  // not a number
            vec!["--cwd", "/w", "--shell", "x", "--", "sh"],   // unknown flag
        ] {
            assert!(parse(args(&bad)).is_err(), "{bad:?} was accepted");
        }
    }
}
