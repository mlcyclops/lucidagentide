// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine start and supervision (port of the engine half of `desktop/main.ts`).
//!
//! Pure decision cores first, each a port of one TypeScript module:
//! [`launch`] (spawn command and environment), [`port_guard`] (the nonce handshake), [`orphan`]
//! (reaping our own orphan), [`parent_watch`], [`discovery`], [`reaper`] (leftovers of an unclean run).
//! [`launch_keys`] holds the per-launch token and nonce, [`supervisor`] the start, health, restart and stop
//! loop over a [`supervisor::Spawner`] seam.

mod js;

pub mod discovery;
pub mod launch;
pub mod launch_keys;
pub mod orphan;
pub mod parent_watch;
pub mod port_guard;
pub mod reaper;
pub mod supervisor;

/// A program and its argv, as the TypeScript `{ cmd, args, env? }` specs: spawned directly, never
/// through a shell string (`env` holds extra variables merged over the parent's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Extra environment for this one command.
    pub env: Vec<(String, String)>,
}

impl CommandSpec {
    fn new(cmd: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            cmd: cmd.into(),
            args,
            env: Vec::new(),
        }
    }
}

/// `system32Exe` (`desktop/exe_path.ts:87`): `<SystemRoot>\System32\<name>`, `C:\Windows` when
/// `SystemRoot` is unset or not fully qualified. `system_root` is the `SystemRoot` env value.
pub fn system32_exe(name: &str, system_root: Option<&str>) -> String {
    let root = system_root
        .filter(|r| win_fully_qualified(r))
        .unwrap_or("C:\\Windows");
    win_join(&[root, "System32", name])
}

/// `powershellExe` (`desktop/exe_path.ts:93`): Windows PowerShell 5.1 by absolute path.
pub fn powershell_exe(system_root: Option<&str>) -> String {
    system32_exe("WindowsPowerShell\\v1.0\\powershell.exe", system_root)
}

/// `path.win32.isAbsolute`-strict form Node calls fully qualified: `X:\`, `X:/` or a UNC `\\`.
fn win_fully_qualified(p: &str) -> bool {
    let b = p.as_bytes();
    let sep = |c: Option<&u8>| matches!(c, Some(b'\\' | b'/'));
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && sep(b.get(2)))
        || (sep(b.first()) && sep(b.get(1)))
}

/// `path.win32.join` for the absolute, dot-free parts used here: `/` becomes `\` and separator runs
/// collapse (a leading UNC `\\` kept).
fn win_join(parts: &[&str]) -> String {
    let joined = parts.join("\\").replace('/', "\\");
    let unc = joined.starts_with("\\\\");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if c == '\\' && out.ends_with('\\') && !(unc && out.len() == 1) {
            continue;
        }
        out.push(c);
    }
    out
}

/// Run `spec` to completion, killing it after `timeout` (Node `execFile`'s `timeout`), with no
/// console window. stdout and stderr are captured; stdin is closed.
///
/// # Errors
/// Spawn failure, or `TimedOut` when the deadline passed.
pub(crate) fn run_with_timeout(
    spec: &CommandSpec,
    timeout: std::time::Duration,
) -> std::io::Result<std::process::Output> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(&spec.cmd);
    cmd.args(&spec.args)
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn()?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("{} timed out", spec.cmd),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// Drain a pipe on a thread so a chatty child never blocks on a full pipe while we poll.
fn drain<R: std::io::Read + Send + 'static>(p: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = p {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    })
}

/// `windowsHide: true`: `CREATE_NO_WINDOW` on Windows, nothing elsewhere.
pub(crate) fn hide_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}
