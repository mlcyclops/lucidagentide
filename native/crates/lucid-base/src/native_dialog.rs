// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The real OS folder dialog for the browser build (port of `desktop/native_dialog.ts`,
//! ADR-0265), and the child runner it shares with the device unlock.
//!
//! - win32: `powershell` and `IFileOpenDialog`, with the bundled helper as a fallback.
//! - darwin: `osascript`.
//! - linux: `zenity`, then `kdialog`; both need a display.
//!
//! Caller text travels in environment variables or as its own argv element, never inside a
//! shell-parsed string.

use std::collections::HashMap;
use std::fmt;
use std::hash::BuildHasher;
use std::io::{ErrorKind, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::exe_path::{absolute_program, is_executable, powershell_exe};
use crate::jsnode::{host_platform, js_trim, slice_utf16};

/// What to ask the user.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct NativePickOpts {
    /// The dialog title.
    pub title: Option<String>,
    /// The confirm button label (win32).
    pub button_label: Option<String>,
    /// Absolute path of the bundled `lucid-appcontainer.exe`: when the PowerShell picker cannot
    /// run (Constrained Language Mode), win32 falls back to `<helper> --pick-folder`.
    pub helper_fallback: Option<String>,
}

/// The dialog's answer.
///
/// `supported: false`: no native dialog here, use the in-app browser. `supported: true` with no
/// path: the user canceled; do not ask again.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct NativePickResult {
    /// Whether a native dialog ran.
    pub supported: bool,
    /// The picked absolute path.
    pub path: Option<String>,
    /// Why the dialog could not open, when known. Diagnostic text only.
    pub reason: Option<String>,
}

impl NativePickResult {
    fn answered(path: Option<String>) -> Self {
        Self {
            supported: true,
            path,
            reason: None,
        }
    }

    fn unsupported(reason: Option<String>) -> Self {
        Self {
            supported: false,
            path: None,
            reason,
        }
    }
}

/// The one-line cause of a failed win32 picker run, from `PowerShell`'s stderr.
pub fn win_pick_failure_reason(stderr: &str) -> String {
    if stderr.to_ascii_lowercase().contains("language mode") {
        return "PowerShell is in Constrained Language Mode (Smart App Control or WDAC), which blocks the folder dialog script".to_owned();
    }
    stderr
        .split('\n')
        .map(js_trim)
        .find(|l| !l.is_empty())
        .map_or_else(
            || "the folder dialog script produced no result".to_owned(),
            |line| {
                format!(
                    "the folder dialog script failed: {}",
                    slice_utf16(line, 160)
                )
            },
        )
}

/// The parsed stdout of a win32 picker run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum PickParse {
    /// The user picked this path.
    Picked(String),
    /// The user canceled.
    Cancelled,
    /// Neither mark, or a picked mark with no path.
    Error,
}

/// Stdout mark before a picked path, so compiler noise is never read as one.
pub const PICKED_MARK: &str = "LUCID_PICKED::";
/// Stdout mark of a cancel.
pub const CANCEL_MARK: &str = "LUCID_CANCELLED::";

/// A user may leave a dialog open for a long time; this only reaps an abandoned one.
pub const DIALOG_TIMEOUT: Duration = Duration::from_mins(10);

/// The most a child may print on one stream. A dialog prints one path.
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

/// How long after the child exits its pipes are still read.
const DRAIN_GRACE: Duration = Duration::from_secs(1);

/// The powershell program, read from stdin; title and label come from the environment.
pub fn win_pick_script() -> &'static str {
    WIN_PICK_SCRIPT
}

/// Parses a win32 picker run's stdout.
pub fn parse_win_pick(stdout: &str) -> PickParse {
    if let Some((_, after)) = stdout.rsplit_once(PICKED_MARK) {
        let path = js_trim(after.split('\n').next().unwrap_or_default());
        return if path.is_empty() {
            PickParse::Error
        } else {
            PickParse::Picked(path.to_owned())
        };
    }
    if stdout.contains(CANCEL_MARK) {
        PickParse::Cancelled
    } else {
        PickParse::Error
    }
}

/// Escapes text for a double-quoted `AppleScript` string literal.
pub fn escape_apple_script(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The single-expression `AppleScript` source for `osascript -e`.
pub fn mac_pick_source(title: &str) -> String {
    format!(
        "POSIX path of (choose folder with prompt \"{}\")",
        escape_apple_script(title)
    )
}

/// The linux commands, tried in order. `home` is `$HOME`.
pub fn linux_pick_commands(title: &str, home: Option<&str>) -> [Vec<String>; 2] {
    let argv = |parts: [&str; 5]| parts.map(str::to_owned).to_vec();
    [
        argv([
            "zenity",
            "--file-selection",
            "--directory",
            "--title",
            title,
        ]),
        argv([
            "kdialog",
            "--getexistingdirectory",
            home.filter(|h| !h.is_empty()).unwrap_or("~"),
            "--title",
            title,
        ]),
    ]
}

/// What a child is given. `Debug` hides the text and the values.
#[derive(Clone, Copy)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS options object"
)]
pub struct RunOptions<'a> {
    /// Written to stdin, which is then closed; `None` gives the child no stdin.
    pub stdin_text: Option<&'a str>,
    /// Changes to the inherited environment; `None` removes the variable.
    pub env: &'a [(&'a str, Option<&'a str>)],
    /// When the child is killed.
    pub timeout: Duration,
}

impl Default for RunOptions<'_> {
    fn default() -> Self {
        Self {
            stdin_text: None,
            env: &[],
            timeout: DIALOG_TIMEOUT,
        }
    }
}

impl fmt::Debug for RunOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunOptions")
            .field("stdin_bytes", &self.stdin_text.map(str::len))
            .field("env", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// What a child printed. `exit_code` is -1 when it could not start, was killed, or printed past
/// [`MAX_OUTPUT_BYTES`] (the streams are then empty). `Debug` hides the streams.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS return type"
)]
pub struct RunOutput {
    /// The exit status.
    pub exit_code: i32,
    /// Standard output, decoded lossily.
    pub stdout: String,
    /// Standard error, decoded lossily.
    pub stderr: String,
}

impl fmt::Debug for RunOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunOutput")
            .field("exit_code", &self.exit_code)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .finish()
    }
}

const FAILED_RUN: RunOutput = RunOutput {
    exit_code: -1,
    stdout: String::new(),
    stderr: String::new(),
};

/// Reads a pipe on its own thread, so the caller can stop waiting for it. The thread reads at
/// most one byte past the cap and stops at the first chunk after `deadline`.
// ponytail: a thread blocked on a silent pipe that a grandchild holds ends only when it closes;
// std has no portable read timeout on a pipe.
fn drain(pipe: Option<impl Read + Send + 'static>, deadline: Instant) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    let Some(pipe) = pipe else { return rx };
    let cap = u64::try_from(MAX_OUTPUT_BYTES).map_or(u64::MAX, |c| c.saturating_add(1));
    std::thread::spawn(move || {
        let mut pipe = pipe.take(cap);
        let mut chunk = [0; 8192];
        while Instant::now() < deadline {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let read = chunk.get(..n).unwrap_or_default().to_vec();
                    if tx.send(read).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });
    rx
}

/// Everything the pipe yields until it closes or `end` passes; `None` past the cap.
fn collect(rx: &Receiver<Vec<u8>>, end: Instant) -> Option<String> {
    let mut bytes = Vec::new();
    while let Ok(chunk) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        bytes.extend(chunk);
        if bytes.len() > MAX_OUTPUT_BYTES {
            return None;
        }
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// The process environment, decoded lossily as node does.
fn host_env() -> HashMap<String, String> {
    std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// The command for `argv`: a bare program name is resolved on the absolute entries of the
/// child's `PATH`, never against the working folder.
fn command(argv: &[String], env: &[(&str, Option<&str>)]) -> Option<Command> {
    let (program, rest) = argv.split_first()?;
    let mut vars = host_env();
    for (key, value) in env {
        match value {
            Some(value) => vars.insert((*key).to_owned(), (*value).to_owned()),
            None => vars.remove(*key),
        };
    }
    let program = absolute_program(program, &vars, host_platform(), is_executable).ok()?;
    let mut command = Command::new(program);
    command.args(rest);
    for (key, value) in env {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    // `windowsHide`: CREATE_NO_WINDOW.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    Some(command)
}

/// Waits for the child until `deadline`, then kills it.
fn wait_until(child: &mut Child, deadline: Instant) -> Option<i32> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                // Already gone is fine: the wait below reaps it either way.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Runs `argv` to completion and returns what it printed. Blocks the calling thread.
pub fn run_to_text(argv: &[String], options: RunOptions<'_>) -> RunOutput {
    let Some(mut command) = command(argv, options.env) else {
        return FAILED_RUN;
    };
    command
        .stdin(if options.stdin_text.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = command.spawn() else {
        return FAILED_RUN;
    };
    let deadline = Instant::now() + options.timeout;
    if let (Some(mut stdin), Some(text)) = (child.stdin.take(), options.stdin_text) {
        let text = text.to_owned();
        // A thread, so a child that never reads cannot block the deadline; killing it ends the write.
        std::thread::spawn(move || {
            // The child closing stdin early is its business: the exit code tells.
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let out = drain(child.stdout.take(), deadline + DRAIN_GRACE);
    let err = drain(child.stderr.take(), deadline + DRAIN_GRACE);
    let code = wait_until(&mut child, deadline);
    let end = Instant::now() + DRAIN_GRACE;
    match (collect(&out, end), collect(&err, end)) {
        (Some(stdout), Some(stderr)) => RunOutput {
            exit_code: code.unwrap_or(-1),
            stdout,
            stderr,
        },
        _ => FAILED_RUN,
    }
}

fn win_pick<S: BuildHasher>(
    opts: &NativePickOpts,
    env: &HashMap<String, String, S>,
    run: &mut impl FnMut(&[String], RunOptions<'_>) -> RunOutput,
) -> NativePickResult {
    let title = opts.title.as_deref().unwrap_or("Choose a folder");
    // -Sta: IFileOpenDialog needs a single-threaded apartment.
    let argv = [
        powershell_exe(env),
        "-NoProfile".to_owned(),
        "-NonInteractive".to_owned(),
        "-Sta".to_owned(),
        "-ExecutionPolicy".to_owned(),
        "Bypass".to_owned(),
        "-Command".to_owned(),
        "-".to_owned(),
    ];
    let texts = [
        ("LUCID_PICK_TITLE", Some(title)),
        (
            "LUCID_PICK_OK",
            Some(opts.button_label.as_deref().unwrap_or_default()),
        ),
    ];
    let script = RunOptions {
        stdin_text: Some(WIN_PICK_SCRIPT),
        env: &texts,
        ..RunOptions::default()
    };
    let out = run(&argv, script);
    match parse_win_pick(&out.stdout) {
        PickParse::Picked(path) => return NativePickResult::answered(Some(path)),
        PickParse::Cancelled => return NativePickResult::answered(None),
        PickParse::Error => {}
    }
    let reason = win_pick_failure_reason(&out.stderr);
    let Some(helper) = opts.helper_fallback.as_deref().filter(|h| !h.is_empty()) else {
        return NativePickResult::unsupported(Some(reason));
    };
    let argv = [
        helper.to_owned(),
        "--pick-folder".to_owned(),
        title.to_owned(),
    ];
    let fallback = run(&argv, RunOptions::default());
    match parse_win_pick(&fallback.stdout) {
        PickParse::Picked(path) => NativePickResult::answered(Some(path)),
        PickParse::Cancelled => NativePickResult::answered(None),
        PickParse::Error => {
            let why = slice_utf16(js_trim(&fallback.stderr), 120);
            let separator = if why.is_empty() { "" } else { ": " };
            NativePickResult::unsupported(Some(format!(
                "{reason}; the helper fallback also failed{separator}{why}"
            )))
        }
    }
}

fn mac_pick(
    opts: &NativePickOpts,
    run: &mut impl FnMut(&[String], RunOptions<'_>) -> RunOutput,
) -> NativePickResult {
    let title = opts.title.as_deref().unwrap_or("Choose a folder");
    let argv = [
        "osascript".to_owned(),
        "-e".to_owned(),
        mac_pick_source(title),
    ];
    let out = run(&argv, RunOptions::default());
    let path = js_trim(&out.stdout);
    if out.exit_code == 0 && !path.is_empty() {
        NativePickResult::answered(Some(path.to_owned()))
    } else if out.stderr.contains("-128") {
        NativePickResult::answered(None)
    } else {
        NativePickResult::unsupported(None)
    }
}

fn linux_pick<S: BuildHasher>(
    opts: &NativePickOpts,
    env: &HashMap<String, String, S>,
    run: &mut impl FnMut(&[String], RunOptions<'_>) -> RunOutput,
) -> NativePickResult {
    let set = |key: &str| env.get(key).is_some_and(|v| !v.is_empty());
    if !set("DISPLAY") && !set("WAYLAND_DISPLAY") {
        return NativePickResult::unsupported(None); // headless
    }
    let title = opts.title.as_deref().unwrap_or("Choose a folder");
    for argv in linux_pick_commands(title, env.get("HOME").map(String::as_str)) {
        let out = run(&argv, RunOptions::default());
        let path = js_trim(&out.stdout);
        if out.exit_code == 0 && !path.is_empty() {
            return NativePickResult::answered(Some(path.to_owned()));
        }
        if out.exit_code == 1 {
            return NativePickResult::answered(None); // the dialog's cancel
        }
    }
    NativePickResult::unsupported(None)
}

/// Clears the one-dialog flag, also on an unwind.
struct Open<'a>(&'a AtomicBool);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// [`pick_folder_native`] with its host passed in: `platform` is node's `process.platform`,
/// `in_flight` the one-dialog-at-a-time flag, `run` the child runner.
pub fn pick_folder_native_with<S: BuildHasher>(
    opts: &NativePickOpts,
    platform: &str,
    env: &HashMap<String, String, S>,
    in_flight: &AtomicBool,
    mut run: impl FnMut(&[String], RunOptions<'_>) -> RunOutput,
) -> NativePickResult {
    // A second ask reads as a cancel: never a second stacked dialog, and never the in-app
    // browser behind the open native one.
    if in_flight.swap(true, Ordering::SeqCst) {
        return NativePickResult::answered(None);
    }
    let _open = Open(in_flight);
    match platform {
        "win32" => win_pick(opts, env, &mut run),
        "darwin" => mac_pick(opts, &mut run),
        _ => linux_pick(opts, env, &mut run),
    }
}

/// Opens the native folder dialog on this machine and waits for the user's choice. Blocks the
/// calling thread for as long as the dialog is open.
pub fn pick_folder_native(opts: &NativePickOpts) -> NativePickResult {
    static IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    let env = host_env();
    pick_folder_native_with(opts, host_platform(), &env, &IN_FLIGHT, run_to_text)
}

const WIN_PICK_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

[ComImport, Guid("42f85136-db7e-439c-85f1-e4075d135fc8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IFileDialog
{
    [PreserveSig] uint Show(IntPtr hwndParent);
    void SetFileTypes(uint cFileTypes, IntPtr rgFilterSpec);
    void SetFileTypeIndex(uint iFileType);
    void GetFileTypeIndex(out uint piFileType);
    void Advise(IntPtr pfde, out uint pdwCookie);
    void Unadvise(uint dwCookie);
    void SetOptions(uint fos);
    void GetOptions(out uint pfos);
    void SetDefaultFolder(IntPtr psi);
    void SetFolder(IntPtr psi);
    void GetFolder(out IntPtr ppsi);
    void GetCurrentSelection(out IntPtr ppsi);
    void SetFileName([MarshalAs(UnmanagedType.LPWStr)] string pszName);
    void GetFileName(out IntPtr pszName);
    void SetTitle([MarshalAs(UnmanagedType.LPWStr)] string pszTitle);
    void SetOkButtonLabel([MarshalAs(UnmanagedType.LPWStr)] string pszText);
    void SetFileNameLabel([MarshalAs(UnmanagedType.LPWStr)] string pszLabel);
    void GetResult(out IShellItem ppsi);
    void AddPlace(IntPtr psi, uint fdap);
    void SetDefaultExtension([MarshalAs(UnmanagedType.LPWStr)] string pszDefaultExtension);
    void Close(uint hr);
    void SetClientGuid(ref Guid guid);
    void ClearClientData();
    void SetFilter(IntPtr pFilter);
}

[ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IShellItem
{
    void BindToHandler(IntPtr pbc, ref Guid bhid, ref Guid riid, out IntPtr ppv);
    void GetParent(out IShellItem ppsi);
    void GetDisplayName(uint sigdnName, out IntPtr ppszName);
    void GetAttributes(uint sfgaoMask, out uint psfgaoAttribs);
    void Compare(IShellItem psi, uint hint, out int piOrder);
}

[ComImport, Guid("DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7")]
public class FileOpenDialogRCW { }

public static class LucidFolderPicker
{
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    public static string Pick(string title, string okLabel)
    {
        IFileDialog dlg = (IFileDialog)(object)new FileOpenDialogRCW();
        uint opts;
        dlg.GetOptions(out opts);
        // FOS_PICKFOLDERS (0x20) | FOS_FORCEFILESYSTEM (0x40) | FOS_NOCHANGEDIR (0x8)
        dlg.SetOptions(opts | 0x20u | 0x40u | 0x8u);
        if (!String.IsNullOrEmpty(title)) dlg.SetTitle(title);
        if (!String.IsNullOrEmpty(okLabel)) dlg.SetOkButtonLabel(okLabel);
        // Owner = whatever is foreground (the user's browser), so the dialog lands on top of it.
        if (dlg.Show(GetForegroundWindow()) != 0) return null; // canceled (or failed): both read as cancel
        IShellItem item;
        dlg.GetResult(out item);
        IntPtr ptr;
        item.GetDisplayName(0x80058000u, out ptr); // SIGDN_FILESYSPATH
        try { return Marshal.PtrToStringUni(ptr); }
        finally { Marshal.FreeCoTaskMem(ptr); }
    }
}
'@
$picked = [LucidFolderPicker]::Pick([string]$env:LUCID_PICK_TITLE, [string]$env:LUCID_PICK_OK)
if ($picked) { [Console]::Out.Write('LUCID_PICKED::' + $picked) } else { [Console]::Out.Write('LUCID_CANCELLED::') }
"#;
