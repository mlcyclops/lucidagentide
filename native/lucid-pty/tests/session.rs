// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The built lucid-pty, end to end: a real pseudo terminal runs a shell command, its output arrives in `O` frames,
//! typed input reaches the program, and `X` carries the exit code. ConPTY asks the terminal where its cursor is
//! (`ESC [ 6 n`) before it shows output; the test answers like xterm.js does.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_lucid-pty");

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

struct Run {
    output: String,
    exit: Option<u32>,
    error: Option<String>,
    started: bool,
}

/// Start `program args` under lucid-pty, send `input` once the program started, and collect frames until it exits.
fn session(program: &str, args: &[&str], input: Option<&[u8]>) -> Run {
    session_env(program, args, input, None)
}

/// `session`, with lucid-pty given exactly `env` instead of this test's environment.
fn session_env(program: &str, args: &[&str], input: Option<&[u8]>, env: Option<&[(&str, String)]>) -> Run {
    let dir = std::env::temp_dir();
    let mut cmd = Command::new(BIN);
    cmd.arg("run").arg("--cwd").arg(&dir).arg("--cols").arg("100").arg("--rows").arg("30").arg("--").arg(program).args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(env) = env {
        cmd.env_clear().envs(env.iter().map(|(k, v)| (*k, v.as_str())));
    }
    let mut child = cmd.spawn().expect("lucid-pty runs");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut run = Run { output: String::new(), exit: None, error: None, started: false };
    let mut pending: Vec<u8> = Vec::new();
    let mut sent_input = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while run.exit.is_none() && run.error.is_none() && Instant::now() < deadline {
        let Ok(bytes) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
        pending.extend(bytes);
        while pending.len() >= 5 {
            let len = u32::from_le_bytes([pending[1], pending[2], pending[3], pending[4]]) as usize;
            if pending.len() < 5 + len {
                break;
            }
            let kind = pending[0];
            let payload: Vec<u8> = pending[5..5 + len].to_vec();
            pending.drain(..5 + len);
            match kind {
                b'S' => {
                    assert_eq!(payload.len(), 4);
                    run.started = true;
                }
                b'O' => {
                    let text = String::from_utf8_lossy(&payload).into_owned();
                    if text.contains("\x1b[6n") {
                        let _ = stdin.write_all(&frame(b'I', b"\x1b[1;1R"));
                    }
                    run.output.push_str(&text);
                }
                b'X' => run.exit = Some(u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]])),
                b'E' => run.error = Some(String::from_utf8_lossy(&payload).into_owned()),
                other => panic!("unexpected frame kind {other}"),
            }
        }
        if run.started && !sent_input {
            if let Some(i) = input {
                stdin.write_all(&frame(b'R', &[120, 0, 40, 0])).unwrap();
                stdin.write_all(&frame(b'I', i)).unwrap();
            }
            sent_input = true;
        }
    }
    drop(stdin);
    let _ = child.wait();
    run
}

#[test]
fn a_command_prints_through_the_terminal_and_exits_with_its_code() {
    let r = if cfg!(windows) {
        session("cmd.exe", &["/d", "/c", "echo lucid-pty-ok"], None)
    } else {
        session("/bin/sh", &["-c", "echo lucid-pty-ok"], None)
    };
    assert!(r.started, "no started frame; output: {:?} error: {:?}", r.output, r.error);
    assert!(r.output.contains("lucid-pty-ok"), "output was {:?}", r.output);
    assert_eq!(r.exit, Some(0));
}

#[test]
fn typed_input_reaches_the_program_after_a_resize() {
    let r = if cfg!(windows) {
        session("cmd.exe", &["/d", "/q"], Some(b"echo typed-%OS%-ok\rexit 3\r"))
    } else {
        session("/bin/sh", &[], Some(b"echo typed-$((40+2))-ok\rexit 3\r"))
    };
    let want = if cfg!(windows) { "typed-Windows_NT-ok" } else { "typed-42-ok" };
    assert!(r.output.contains(want), "output was {:?}", r.output);
    assert_eq!(r.exit, Some(3));
}

/// P-TERM.2 (ADR-0801): the program gets exactly lucid-pty's environment. portable-pty's base environment would add
/// the Windows registry's system and user variables (OS=Windows_NT is always among them) and SHELL on Unix, handing
/// back what the engine scrubbed.
#[test]
fn the_program_gets_exactly_the_environment_it_was_given() {
    let r = if cfg!(windows) {
        let root = std::env::var("SystemRoot").expect("SystemRoot");
        let cmd = format!("{root}\\System32\\cmd.exe");
        session_env(&cmd, &["/d", "/c", "set"], None, Some(&[("SystemRoot", root), ("LUCID_PTY_MARK", "present".into())]))
    } else {
        session_env("/usr/bin/env", &[], None, Some(&[("PATH", "/usr/bin:/bin".into()), ("LUCID_PTY_MARK", "present".into())]))
    };
    assert!(r.output.contains("LUCID_PTY_MARK=present"), "output was {:?} error: {:?}", r.output, r.error);
    let added = if cfg!(windows) { "OS=Windows_NT" } else { "SHELL=" };
    assert!(!r.output.contains(added), "{added} reached the program: {:?}", r.output);
    assert_eq!(r.exit, Some(0));
}

/// Is process `pid` still running?
fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output().expect("tasklist runs");
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    } else {
        Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    }
}

/// P-TERM.2 (ADR-0801): `K` ends the program's whole tree. The program starts a child that prints its own pid and
/// sleeps (a .cmd shim's cmd.exe running node is this shape); after `K` lucid-pty reports the exit and that child is
/// gone too.
#[test]
fn killing_the_terminal_ends_the_programs_own_children() {
    let (program, args): (&str, Vec<&str>) = if cfg!(windows) {
        ("cmd.exe", vec!["/d", "/c", "powershell.exe", "-NoProfile", "-Command", "Write-Output ('GRANDCHILD=' + $PID + '='); Start-Sleep -Seconds 120"])
    } else {
        ("/bin/sh", vec!["-c", "sleep 120 & echo GRANDCHILD=$!=; wait"])
    };
    let mut child = Command::new(BIN)
        .arg("run").arg("--cwd").arg(std::env::temp_dir()).arg("--cols").arg("120").arg("--rows").arg("30").arg("--").arg(program).args(&args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().expect("lucid-pty runs");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let (mut output, mut pending, mut grandchild, mut exit) = (String::new(), Vec::<u8>::new(), None::<u32>, None::<u32>);
    let deadline = Instant::now() + Duration::from_secs(60);
    while exit.is_none() && Instant::now() < deadline {
        let Ok(bytes) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
        pending.extend(bytes);
        while pending.len() >= 5 {
            let len = u32::from_le_bytes([pending[1], pending[2], pending[3], pending[4]]) as usize;
            if pending.len() < 5 + len {
                break;
            }
            let kind = pending[0];
            let payload: Vec<u8> = pending[5..5 + len].to_vec();
            pending.drain(..5 + len);
            match kind {
                b'O' => {
                    let text = String::from_utf8_lossy(&payload).into_owned();
                    if text.contains("\x1b[6n") {
                        let _ = stdin.write_all(&frame(b'I', b"\x1b[1;1R"));
                    }
                    output.push_str(&text);
                    if grandchild.is_none() {
                        if let Some(at) = output.find("GRANDCHILD=") {
                            let rest = &output[at + "GRANDCHILD=".len()..];
                            if let Some(end) = rest.find('=') {
                                grandchild = rest[..end].trim().parse().ok();
                                stdin.write_all(&frame(b'K', &[])).unwrap();
                            }
                        }
                    }
                }
                b'X' => exit = Some(u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]])),
                b'E' => panic!("error frame: {}", String::from_utf8_lossy(&payload)),
                _ => {}
            }
        }
    }
    let pid = grandchild.unwrap_or_else(|| panic!("the child never printed its pid; output: {output:?}"));
    assert!(exit.is_some(), "no exit frame after K; output: {output:?}");
    let gone = Instant::now() + Duration::from_secs(10);
    while alive(pid) && Instant::now() < gone {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(pid), "the program's child {pid} outlived the killed terminal");
    drop(stdin);
    let _ = child.wait();
}

#[test]
fn a_program_that_cannot_start_is_an_error_frame() {
    let r = session("lucid-pty-no-such-program-xyz", &[], None);
    assert!(r.exit.is_none());
    assert!(r.error.is_some(), "output was {:?}", r.output);
}

#[test]
fn closing_stdin_ends_the_program() {
    let started = Instant::now();
    let mut child = Command::new(BIN)
        .arg("run").arg("--cwd").arg(std::env::temp_dir()).arg("--")
        .arg(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" })
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().expect("lucid-pty runs");
    std::thread::sleep(Duration::from_millis(500));
    drop(child.stdin.take());
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "lucid-pty outlived its closed stdin");
        std::thread::sleep(Duration::from_millis(100));
    }
}
