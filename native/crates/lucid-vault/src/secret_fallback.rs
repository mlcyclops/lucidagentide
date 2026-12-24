// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The text-file fallback for the agent-triggered secret dialog (port of `secret_fallback.ts`, ADR-0476).
//!
//! When the dialog captures nothing, the engine:
//! 1. picks a PRIVATE temp base: never the workspace, never a synced folder, never the roaming profile;
//! 2. creates a fresh random directory there, readable by the current user only (POSIX 0700 and 0600;
//!    Windows: inheritance removed and one full-control ACE for the user's SID) and VERIFIES that. Any
//!    failure removes what was created and refuses: no "best effort" plaintext file;
//! 3. opens the empty file in the OS editor with a fixed argv, no shell;
//! 4. polls for a non-empty save that is stable across two polls, reads it, overwrites the bytes with zeros,
//!    deletes the file and its directory, and hands the text to the caller.
//!
//! Every such directory holds an owner marker (the creating pid); [`sweep_orphan_temp_dirs`] wipes and
//! removes what a killed engine left behind. Values never reach a log line or a `Debug` output.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::hash::BuildHasher;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use lucid_base::exe_path::system32_exe;
use lucid_base::synced_path::{SyncedPathEnv, is_synced_path};
use regex::Regex;

use crate::meetings_hub::MEETING_HUB_TOKEN_ENV;
use crate::{js, js_trim};

/// A secret file larger than this is not a secret someone pasted; it is refused and wiped.
pub const MAX_SECRET_FILE_BYTES: u64 = 64 * 1024;
/// The notepad fallback's directory prefix.
pub const FALLBACK_DIR_PREFIX: &str = "lucid-secret-";
/// The owner marker inside every user-only directory: the creating pid.
const OWNER_MARKER: &str = "owner.pid";
/// TS `pollMs` default.
const DEFAULT_POLL: Duration = Duration::from_millis(500);
/// TS `timeoutMs` default.
const DEFAULT_TIMEOUT: Duration = Duration::from_mins(10);

/// The fallback cannot be offered safely. The message is user-facing and holds no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackRefused(String);

impl FallbackRefused {
    fn new(message: impl Into<String>) -> Self {
        FallbackRefused(message.into())
    }

    /// TS wraps every other error this way.
    fn creating(e: &io::Error) -> Self {
        let detail = e.to_string();
        Self::new(format!(
            "the temp file could not be created: {}",
            js::utf16_head(&detail, 160)
        ))
    }
}

impl fmt::Display for FallbackRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FallbackRefused {}

/// What the watcher hands back.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed TS union")]
pub enum FallbackRead {
    /// The saved text (TS `{ value }`).
    Value(String),
    /// A refusal after the file was wiped (TS `{ error }`).
    Refused(String),
    /// Disposed or timed out first (TS `null`).
    Closed,
}

impl fmt::Debug for FallbackRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FallbackRead::Value(_) => f.write_str("Value(<redacted>)"),
            FallbackRead::Refused(why) => f.debug_tuple("Refused").field(why).finish(),
            FallbackRead::Closed => f.write_str("Closed"),
        }
    }
}

/// The machine facts TS reads from `process` and `os`.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct HostEnv {
    /// The process environment.
    pub env: HashMap<String, String>,
    /// The home directory.
    pub home: String,
    /// TS `process.platform`.
    pub platform: String,
}

impl fmt::Debug for HostEnv {
    /// The environment can hold tokens, so only the variable count is printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostEnv")
            .field("vars", &self.env.len())
            .field("home", &self.home)
            .field("platform", &self.platform)
            .finish()
    }
}

impl HostEnv {
    /// This process. Text that is not UTF-8 is read lossily, as JS reads it: a guard variable must not pass
    /// for unset. The Meeting Hub bearer is never part of the snapshot, which is handed on to children
    /// ([`crate::meetings_hub::take_env_token`]). The home folder is Node's `os.homedir()` (on Windows
    /// `USERPROFILE`, never `HOME`); empty when the OS knows none.
    pub fn current() -> HostEnv {
        let is_bearer = |name: &str| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case(MEETING_HUB_TOKEN_ENV)
            } else {
                name == MEETING_HUB_TOKEN_ENV
            }
        };
        let env = std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .filter(|(k, _)| !is_bearer(k))
            .collect();
        let home = std::env::home_dir()
            .and_then(|h| h.into_os_string().into_string().ok())
            .unwrap_or_default();
        let platform = match std::env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            other => other,
        };
        HostEnv {
            env,
            home,
            platform: platform.to_owned(),
        }
    }

    /// A variable's value, `None` when unset or empty. Windows names are case-insensitive.
    pub(crate) fn var(&self, name: &str) -> Option<&str> {
        let value = if self.platform == "win32" {
            lucid_base::exe_path::env_value(&self.env, name)
        } else {
            self.env.get(name).map(String::as_str)
        };
        value.filter(|v| !v.is_empty())
    }
}

/// Makes a directory user-only (test seam).
pub type Restrict<'a> = &'a dyn Fn(&Path) -> io::Result<()>;
/// Opens the file for the user (test seam).
pub type OpenEditor<'a> = &'a dyn Fn(&Path) -> io::Result<()>;

/// Where a user-only directory may be made, and the test seams of the permission steps.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct DirOptions<'a> {
    /// The machine facts.
    pub host: HostEnv,
    /// The current workspace: nothing is created inside it.
    pub workspace: Option<PathBuf>,
    /// Candidate temp bases in order; `None` uses [`temp_base_candidates`].
    pub bases: Option<Vec<PathBuf>>,
    /// Makes a directory user-only; `None` uses [`restrict_to_user`].
    pub restrict: Option<Restrict<'a>>,
    /// Is a path readable by the current user only? `None` uses [`is_user_only`].
    pub user_only: Option<&'a dyn Fn(&Path) -> bool>,
}

impl DirOptions<'_> {
    /// Real permissions, default bases, no workspace.
    pub fn new(host: HostEnv) -> Self {
        DirOptions {
            host,
            workspace: None,
            bases: None,
            restrict: None,
            user_only: None,
        }
    }

    fn verified(&self, path: &Path) -> bool {
        match self.user_only {
            Some(f) => f(path),
            None => is_user_only(path, &self.host.platform),
        }
    }
}

impl fmt::Debug for DirOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirOptions")
            .field("host", &self.host)
            .field("workspace", &self.workspace)
            .field("bases", &self.bases)
            .finish_non_exhaustive()
    }
}

/// Node `os.tmpdir()`.
fn node_tmpdir(host: &HostEnv) -> String {
    if host.platform == "win32" {
        let mut dir = host.var("TEMP").or_else(|| host.var("TMP")).map_or_else(
            || {
                let root = host.var("SystemRoot").or_else(|| host.var("windir"));
                format!("{}\\temp", root.unwrap_or("C:\\Windows"))
            },
            str::to_owned,
        );
        if dir.len() > 1 && dir.ends_with('\\') && !dir.ends_with(":\\") {
            dir.pop();
        }
        return dir;
    }
    let mut dir = ["TMPDIR", "TMP", "TEMP"]
        .iter()
        .find_map(|k| host.var(k))
        .unwrap_or("/tmp")
        .to_owned();
    if dir.len() > 1 && dir.ends_with('/') {
        dir.pop();
    }
    dir
}

/// Candidate bases for the platform, before filtering.
pub fn temp_base_candidates(host: &HostEnv) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if host.platform == "linux"
        && let Some(runtime) = host.var("XDG_RUNTIME_DIR")
    {
        out.push(PathBuf::from(runtime));
    }
    out.push(PathBuf::from(node_tmpdir(host)));
    if host.platform == "win32"
        && let Some(local) = host.var("LOCALAPPDATA")
    {
        out.push(Path::new(local).join("Temp"));
    }
    out
}

/// Node `path.resolve`: absolute, with `.` and `..` folded without touching the file system.
pub(crate) fn resolve(p: &Path) -> PathBuf {
    let absolute = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in absolute.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Is `base` the workspace or inside it? Windows compares case-insensitively, like `path.win32.relative`.
fn inside_workspace(base: &Path, workspace: &Path, platform: &str) -> bool {
    let fold = |p: &Path| {
        let p = resolve(p);
        if platform == "win32" {
            PathBuf::from(p.to_string_lossy().to_lowercase())
        } else {
            p
        }
    };
    fold(base).starts_with(fold(workspace))
}

/// The first candidate that exists, is absolute, is not synced and is not inside the workspace.
///
/// # Errors
/// [`FallbackRefused`] when no candidate qualifies.
pub fn private_temp_base(opts: &DirOptions<'_>) -> Result<PathBuf, FallbackRefused> {
    let sync = SyncedPathEnv {
        env: &opts.host.env,
        home: &opts.host.home,
        platform: &opts.host.platform,
    };
    let candidates = opts
        .bases
        .clone()
        .unwrap_or_else(|| temp_base_candidates(&opts.host));
    candidates
        .iter()
        .filter(|base| base.is_absolute() && base.exists())
        // A base that is not UTF-8 cannot be checked against the synced folders: skipped.
        .filter(|base| base.to_str().is_some_and(|b| !is_synced_path(b, &sync)))
        .find(|base| {
            !opts
                .workspace
                .as_deref()
                .filter(|w| !w.as_os_str().is_empty())
                .is_some_and(|w| inside_workspace(base, w, &opts.host.platform))
        })
        .map(|base| resolve(base))
        .ok_or_else(|| {
            FallbackRefused::new(
                "there is no private temp folder outside synced folders and the workspace on this computer",
            )
        })
}

// ---- user-only permissions ----

/// The current Windows account.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct WindowsUser {
    /// `DOMAIN\name`.
    pub name: String,
    /// The security identifier.
    pub sid: String,
}

/// `whoami /user /fo csv /nh` to the account name and SID; `None` when the output does not parse.
pub fn parse_whoami_user(out: &str) -> Option<WindowsUser> {
    static ROW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#""([^"]+)","(S-1-[0-9-]+)""#).expect("a literal pattern compiles")
    });
    let m = ROW.captures(out)?;
    Some(WindowsUser {
        name: m[1].to_owned(),
        sid: m[2].to_owned(),
    })
}

/// The trustees of every ACE in an `icacls <path>` listing (the path prefix on the first line removed).
/// Lines without an ACE are skipped.
pub fn parse_icacls_trustees(out: &str, path: &str) -> Vec<String> {
    // JS `^\s*(.+?):\(`.
    static ACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^[\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*([^\n\r\u{2028}\u{2029}]+?):\(",
        )
        .expect("a literal pattern compiles")
    });
    out.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .enumerate()
        .filter_map(|(i, line)| {
            let line = match line.strip_prefix(path) {
                Some(rest) if i == 0 => rest,
                _ => line,
            };
            Some(js_trim(&ACE.captures(line)?[1]).to_owned())
        })
        .collect()
}

/// An icacls trustee that names this user, by account name or SID.
fn is_own_trustee(t: &str, who: &WindowsUser) -> bool {
    let upper = t.to_uppercase();
    let sid = who.sid.to_uppercase();
    t.to_lowercase() == who.name.to_lowercase() || upper == sid || upper == format!("*{sid}")
}

/// True when every ACE belongs to this user and there is at least one.
pub fn icacls_user_only(out: &str, path: &str, who: &WindowsUser) -> bool {
    let trustees = parse_icacls_trustees(out, path);
    !trustees.is_empty() && trustees.iter().all(|t| is_own_trustee(t, who))
}

#[cfg(unix)]
unsafe extern "C" {
    /// getuid(2): takes nothing and cannot fail.
    safe fn getuid() -> u32;
    /// kill(2): takes two integers and touches no memory.
    safe fn kill(pid: i32, sig: i32) -> i32;
}

/// Default restrict: POSIX 0700, or on Windows inheritance removed plus one full-control ACE for the user's
/// SID, inherited by the files created inside.
///
/// # Errors
/// [`FallbackRefused`] or the OS error when the permissions cannot be set.
pub fn restrict_to_user(dir: &Path, platform: &str) -> io::Result<()> {
    if platform == "win32" {
        #[cfg(windows)]
        return windows::restrict(dir).map_err(io::Error::other);
        #[cfg(not(windows))]
        return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// Default verify: POSIX owner is us and no group or other bits; Windows every ACE is the user's.
/// Anything that cannot be checked is false.
pub fn is_user_only(path: &Path, platform: &str) -> bool {
    if platform == "win32" {
        #[cfg(windows)]
        return windows::user_only(path);
        #[cfg(not(windows))]
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        #[expect(
            clippy::verbose_bit_mask,
            reason = "the group and other permission bits"
        )]
        let private = |mode: u32| mode & 0o077 == 0;
        fs::metadata(path).is_ok_and(|m| private(m.mode()) && m.uid() == getuid())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// For a refusal message: who else holds access (Windows only), never a value.
fn foreign_access_note(path: &Path, platform: &str) -> String {
    #[cfg(windows)]
    if platform == "win32" {
        return windows::foreign_access_note(path);
    }
    let _ = (path, platform);
    String::new()
}

#[cfg(windows)]
mod windows {
    //! `whoami` and `icacls` by absolute System32 path: a bare `whoami.exe` resolves through PATH, where Git
    //! for Windows ships a coreutils one that rejects `/user`.

    use std::io::Read as _;
    use std::os::windows::process::CommandExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::{OnceLock, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{
        FallbackRefused, WindowsUser, icacls_user_only, is_own_trustee, parse_icacls_trustees,
        parse_whoami_user,
    };
    use crate::js;

    /// Node `windowsHide`.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const TIMEOUT: Duration = Duration::from_secs(10);
    const MAX_OUTPUT: u64 = 256 * 1024;

    fn system32(name: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .unwrap_or_else(|| "C:\\Windows".into());
        Path::new(&root).join("System32").join(name)
    }

    /// Exit code and stdout. `None` when the program cannot run, overruns the time or size limit.
    fn run(program: &str, args: &[&std::ffi::OsStr]) -> Option<(i32, String)> {
        let mut child = Command::new(system32(program))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .ok()?;
        let pipe = child.stdout.take()?;
        let (send, receive) = mpsc::channel();
        // A thread the OS refuses drops the sender, which reads below as no output.
        let _ = thread::Builder::new().spawn(move || {
            let mut out = Vec::new();
            let read = pipe.take(MAX_OUTPUT + 1).read_to_end(&mut out);
            // The receiver is gone when the caller already gave up.
            let _ = send.send(read.ok().map(|_| out));
        });
        let deadline = Instant::now() + TIMEOUT;
        let out = receive.recv_timeout(TIMEOUT).ok().flatten();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if out.is_some() && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                _ => break None,
            }
        };
        let Some(status) = status else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        let out = out.filter(|o| u64::try_from(o.len()).is_ok_and(|n| n <= MAX_OUTPUT))?;
        Some((
            status.code().unwrap_or(1),
            String::from_utf8_lossy(&out).into_owned(),
        ))
    }

    fn user() -> Result<&'static WindowsUser, FallbackRefused> {
        static USER: OnceLock<WindowsUser> = OnceLock::new();
        if let Some(who) = USER.get() {
            return Ok(who);
        }
        let args = ["/user", "/fo", "csv", "/nh"].map(std::ffi::OsStr::new);
        let who = run("whoami.exe", &args)
            .filter(|(code, _)| *code == 0)
            .and_then(|(_, out)| parse_whoami_user(&out))
            .ok_or_else(|| {
                FallbackRefused::new(
                    "could not identify the current Windows account to lock the file to it",
                )
            })?;
        Ok(USER.get_or_init(|| who))
    }

    fn icacls(dir: &Path, rest: &[&str]) -> Option<(i32, String)> {
        let mut args = vec![dir.as_os_str()];
        args.extend(rest.iter().map(std::ffi::OsStr::new));
        run("icacls.exe", &args)
    }

    fn succeeded(r: Option<(i32, String)>, why: &str) -> Result<String, FallbackRefused> {
        r.filter(|(code, _)| *code == 0)
            .map(|(_, out)| out)
            .ok_or_else(|| FallbackRefused::new(why))
    }

    pub(super) fn restrict(dir: &Path) -> Result<(), FallbackRefused> {
        let who = user()?;
        let grant = format!("*{}:(OI)(CI)F", who.sid);
        succeeded(
            icacls(dir, &["/inheritance:r", "/grant:r", &grant]),
            "Windows refused to restrict the temp folder to your account",
        )?;
        // `/inheritance:r` drops only inherited entries; a new folder can also carry explicit ones.
        let listed = succeeded(
            icacls(dir, &[]),
            "Windows refused to list the temp folder's access entries",
        )?;
        let mut others = parse_icacls_trustees(&listed, &dir.to_string_lossy());
        others.retain(|t| !is_own_trustee(t, who));
        others.sort_unstable();
        others.dedup();
        for t in others {
            succeeded(
                icacls(dir, &["/remove", &t]),
                &format!("Windows refused to remove {t} from the temp folder"),
            )?;
        }
        Ok(())
    }

    pub(super) fn user_only(path: &Path) -> bool {
        let Ok(who) = user() else {
            return false;
        };
        icacls(path, &[]).is_some_and(|(code, out)| {
            code == 0 && icacls_user_only(&out, &path.to_string_lossy(), who)
        })
    }

    pub(super) fn foreign_access_note(path: &Path) -> String {
        let (Ok(who), Some((code, out))) = (user(), icacls(path, &[])) else {
            return String::new();
        };
        if code != 0 {
            return format!(" (icacls exited {code})");
        }
        let mut others = parse_icacls_trustees(&out, &path.to_string_lossy());
        others.retain(|t| !is_own_trustee(t, who));
        if others.is_empty() {
            return format!(" (no access entries read; you are {})", who.name);
        }
        let others = others.join(", ");
        format!(
            " (also: {}; you are {})",
            js::utf16_head(&others, 200),
            who.name
        )
    }
}

// ---- the file ----

/// `O_NONBLOCK`, so opening a FIFO someone put where a file belongs cannot hang the watcher.
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = 0o4000;
/// `O_NONBLOCK` on the BSD family.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
const O_NONBLOCK: i32 = 0x4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Read,
    ReadWrite,
}

/// Opens an existing file without blocking and without creating it.
pub(crate) fn open_existing(path: &Path, access: Access) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(access == Access::ReadWrite);
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd"
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(O_NONBLOCK);
    }
    options.open(path)
}

/// Creates a new file the owner alone can read; fails if it exists (TS `"wx"`, 0600).
///
/// # Errors
/// Something is at `path`, or the file cannot be made.
pub fn create_new_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Node `mkdtempSync(join(base, prefix))`: a new directory with six random characters, mode 0700.
fn make_temp_dir(base: &Path, prefix: &str) -> io::Result<PathBuf> {
    const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only unix sets a mode"))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    for _ in 0..16 {
        let mut random = [0u8; 6];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let suffix: String = random
            .iter()
            .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
            .collect();
        let dir = base.join(format!("{prefix}{suffix}"));
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// Creates `<private temp base>/<prefix>XXXXXX`, user-only (verified), holding an owner marker.
///
/// # Errors
/// [`FallbackRefused`] when any step fails; nothing is left behind.
pub fn create_user_only_dir(
    prefix: &str,
    opts: &DirOptions<'_>,
) -> Result<PathBuf, FallbackRefused> {
    let base = private_temp_base(opts)?;
    let dir = make_temp_dir(&base, prefix).map_err(|e| FallbackRefused::creating(&e))?;
    match mark_owned(&dir, opts) {
        Ok(()) => Ok(dir),
        Err(refused) => {
            // Best effort: the directory holds no secret yet.
            let _ = fs::remove_dir_all(&dir);
            Err(refused)
        }
    }
}

/// Restricts and verifies a new directory and writes its owner marker.
fn mark_owned(dir: &Path, opts: &DirOptions<'_>) -> Result<(), FallbackRefused> {
    match opts.restrict {
        Some(f) => f(dir),
        None => restrict_to_user(dir, &opts.host.platform),
    }
    .map_err(|e| {
        // The default restriction's refusals keep their own words, as the TS `FallbackRefused` does.
        match e
            .get_ref()
            .and_then(|i| i.downcast_ref::<FallbackRefused>())
        {
            Some(refused) => refused.clone(),
            None => FallbackRefused::creating(&e),
        }
    })?;
    if !opts.verified(dir) {
        return Err(FallbackRefused::new(format!(
            "the temp folder could not be made readable by you only{}",
            foreign_access_note(dir, &opts.host.platform)
        )));
    }
    let marker = dir.join(OWNER_MARKER);
    create_new_private(&marker)
        .and_then(|mut f| write!(f, "{}", std::process::id()))
        .map_err(|e| FallbackRefused::creating(&e))?;
    if !opts.verified(&marker) {
        return Err(FallbackRefused::new(
            "the temp file could not be made readable by you only",
        ));
    }
    Ok(())
}

/// The directory and the empty file the user edits.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct UserOnlyFile {
    /// The user-only directory.
    pub dir: PathBuf,
    /// The empty file inside it.
    pub file: PathBuf,
}

impl fmt::Debug for UserOnlyFile {
    /// The path is where the user saves the secret and never reaches the agent, so it is not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UserOnlyFile(<redacted>)")
    }
}

/// TS `label.replace(/[^A-Za-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "secret"`.
fn file_label(label: &str) -> String {
    let mut out = String::new();
    let mut replaced = false;
    for c in label.chars() {
        let keep = c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if keep {
            out.push(c);
        } else if !replaced {
            out.push('-');
        }
        replaced = !keep;
    }
    let short: String = out.trim_matches('-').chars().take(40).collect();
    if short.is_empty() {
        "secret".into()
    } else {
        short
    }
}

/// Creates `<base>/lucid-secret-XXXXXX/paste-<label>-here.txt`, empty, user-only (verified).
///
/// # Errors
/// [`FallbackRefused`] when any step fails; nothing is left behind.
pub fn create_user_only_file(
    label: &str,
    opts: &DirOptions<'_>,
) -> Result<UserOnlyFile, FallbackRefused> {
    let dir = create_user_only_dir(FALLBACK_DIR_PREFIX, opts)?;
    let file = dir.join(format!("paste-{}-here.txt", file_label(label)));
    let made = create_new_private(&file)
        .map_err(|e| FallbackRefused::creating(&e))
        .and_then(|_| {
            if opts.verified(&file) {
                Ok(())
            } else {
                Err(FallbackRefused::new(
                    "the temp file could not be made readable by you only",
                ))
            }
        });
    match made {
        Ok(()) => Ok(UserOnlyFile { dir, file }),
        Err(refused) => {
            // Best effort: the file is still empty.
            let _ = fs::remove_dir_all(&dir);
            Err(refused)
        }
    }
}

/// Text from the saved bytes: UTF-16 (Notepad's "Unicode") or UTF-8, BOM removed. A trailing odd byte of
/// UTF-16 is ignored.
pub fn decode_secret_file(buf: &[u8]) -> String {
    let utf16 = |body: &[u8], unit: fn([u8; 2]) -> u16| {
        char::decode_utf16(body.as_chunks::<2>().0.iter().map(|b| unit(*b)))
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match buf {
        [0xff, 0xfe, body @ ..] => utf16(body, u16::from_le_bytes),
        [0xfe, 0xff, body @ ..] => utf16(body, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, body @ ..] => String::from_utf8_lossy(body).into_owned(),
        _ => String::from_utf8_lossy(buf).into_owned(),
    }
}

/// Writes zeros over the file's current length and syncs.
pub(crate) fn zero_fill(f: &mut File) -> io::Result<()> {
    let meta = f.metadata()?;
    if !meta.is_file() || meta.len() == 0 {
        return Ok(());
    }
    let zeros = vec![0u8; 64 * 1024];
    f.seek(SeekFrom::Start(0))?;
    let mut left = meta.len();
    while left > 0 {
        let n = usize::try_from(left).map_or(zeros.len(), |l| l.min(zeros.len()));
        f.write_all(&zeros[..n])?;
        left -= u64::try_from(n).expect("a buffer length fits u64");
    }
    f.sync_all()
}

/// Overwrites the file's bytes with zeros (fsync), then deletes it. A missing file is already done.
///
/// Best effort on copy-on-write or wear-levelled storage, which may keep the old blocks; the user-only
/// directory bounds that exposure.
///
/// # Errors
/// The file cannot be opened, overwritten or removed.
pub fn wipe_and_delete(file: &Path) -> io::Result<()> {
    wipe_and_delete_with(file, &|_| {})
}

/// [`wipe_and_delete`] with the TS test seam that sees the file between the overwrite and the delete.
///
/// # Errors
/// As [`wipe_and_delete`].
pub fn wipe_and_delete_with(file: &Path, after_overwrite: &dyn Fn(&Path)) -> io::Result<()> {
    let mut f = match open_existing(file, Access::ReadWrite) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    zero_fill(&mut f)?;
    drop(f);
    after_overwrite(file);
    match fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

// ---- the sweep ----

/// What [`sweep_orphan_temp_dirs`] looks at.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct SweepOptions<'a> {
    /// The machine facts.
    pub host: HostEnv,
    /// Also take this process's own directories (graceful shutdown).
    pub include_own: bool,
    /// The temp bases; `None` uses [`temp_base_candidates`].
    pub bases: Option<Vec<PathBuf>>,
    /// TS test seam: sees each file between the overwrite and the delete.
    pub after_overwrite: Option<&'a dyn Fn(&Path)>,
}

impl SweepOptions<'_> {
    /// Default bases, keeping this process's directories.
    pub fn new(host: HostEnv) -> Self {
        SweepOptions {
            host,
            include_own: false,
            bases: None,
            after_overwrite: None,
        }
    }
}

impl fmt::Debug for SweepOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SweepOptions")
            .field("host", &self.host)
            .field("include_own", &self.include_own)
            .field("bases", &self.bases)
            .finish_non_exhaustive()
    }
}

/// How many orphan directories were removed, and how many matching ones were left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct SweepResult {
    /// Wiped and removed.
    pub removed: usize,
    /// Left in place.
    pub kept: usize,
}

/// JS `Number.parseInt(s.trim(), 10)`; `None` for `NaN`.
fn parse_int(s: &str) -> Option<i64> {
    let s = js_trim(s);
    let (sign, rest) = match s.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, s.strip_prefix('+').unwrap_or(s)),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i64>().ok().map(|n| sign * n)
}

/// The pid in the owner marker. The marker is opened once and read through that handle; a symlinked marker
/// is refused.
fn marker_pid(dir: &Path) -> Option<i64> {
    let marker = dir.join(OWNER_MARKER);
    let f = open_existing(&marker, Access::Read).ok()?;
    if !f.metadata().ok()?.is_file() || !fs::symlink_metadata(&marker).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(64).read_to_end(&mut bytes).ok()?;
    parse_int(&String::from_utf8_lossy(&bytes))
}

/// Node `process.kill(pid, 0)`: alive, or not ours to signal.
pub(crate) fn pid_alive(pid: i64) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    #[cfg(unix)]
    {
        kill(pid, 0) == 0 || io::Error::last_os_error().kind() == io::ErrorKind::PermissionDenied
    }
    #[cfg(windows)]
    {
        windows_process::alive(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

#[cfg(windows)]
mod windows_process {
    //! What libuv does for `kill(pid, 0)` on Windows.

    use std::ffi::c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const STILL_ACTIVE: u32 = 259;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    pub(super) fn alive(pid: i32) -> bool {
        let Ok(pid) = u32::try_from(pid) else {
            return false;
        };
        // SAFETY: OpenProcess takes plain integers and returns a handle or null.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
        }
        let mut code = 0;
        // SAFETY: `handle` is open and `code` is a live u32.
        let asked = unsafe { GetExitCodeProcess(handle, &raw mut code) };
        // SAFETY: `handle` came from OpenProcess and is closed exactly once.
        unsafe { CloseHandle(handle) };
        asked != 0 && code == STILL_ACTIVE
    }
}

/// Is the directory entry ours? Another user's directory is never entered: in a shared, sticky temp folder
/// its owner could swap it for a link into our files after the type check.
fn owned_by_us(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        meta.uid() == getuid()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

/// Zeroes and deletes a regular file that is not a link.
fn wipe_orphan(path: &Path, after_overwrite: &dyn Fn(&Path)) -> io::Result<()> {
    let by_name = fs::symlink_metadata(path)?;
    if !by_name.is_file() {
        return Ok(());
    }
    wipe_checked(path, &by_name, after_overwrite)
}

/// Wipes `path` only when the opened handle is still the file `by_name` describes.
fn wipe_checked(
    path: &Path,
    by_name: &fs::Metadata,
    after_overwrite: &dyn Fn(&Path),
) -> io::Result<()> {
    let mut f = open_existing(path, Access::ReadWrite)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let opened = f.metadata()?;
        // The name was swapped between the check and the open: leave what it now points at alone.
        if (opened.dev(), opened.ino()) != (by_name.dev(), by_name.ino()) {
            return Ok(());
        }
    }
    #[cfg(not(unix))]
    let _ = by_name;
    zero_fill(&mut f)?;
    drop(f);
    after_overwrite(path);
    fs::remove_file(path)
}

enum Swept {
    Removed,
    Kept,
    NotADir,
}

fn sweep_one(dir: &Path, opts: &SweepOptions<'_>) -> io::Result<Swept> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Ok(Swept::NotADir);
    }
    if !owned_by_us(&meta) {
        return Ok(Swept::Kept);
    }
    let pid = marker_pid(dir);
    let keep = if pid == Some(i64::from(std::process::id())) {
        !opts.include_own
    } else {
        pid.is_some_and(|p| p > 0 && pid_alive(p))
    };
    if keep {
        return Ok(Swept::Kept);
    }
    for entry in fs::read_dir(dir)? {
        // Best effort: the directory is removed below regardless.
        let _ = wipe_orphan(&entry?.path(), opts.after_overwrite.unwrap_or(&|_| {}));
    }
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(Swept::Removed),
    }
}

/// Wipes and removes leftover `<prefix>*` directories directly under each temp base: the plaintext an engine
/// kill or crash left behind. A directory whose marker names another live process is kept; this process's own
/// are kept unless `include_own`. Never follows a link and never fails.
pub fn sweep_orphan_temp_dirs(prefixes: &[&str], opts: &SweepOptions<'_>) -> SweepResult {
    let mut bases: Vec<PathBuf> = Vec::new();
    for base in opts
        .bases
        .clone()
        .unwrap_or_else(|| temp_base_candidates(&opts.host))
    {
        let base = resolve(&base);
        if !bases.contains(&base) {
            bases.push(base);
        }
    }
    let mut result = SweepResult::default();
    for base in bases {
        let Ok(entries) = fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !prefixes.iter().any(|p| name.starts_with(p)) {
                continue;
            }
            match sweep_one(&entry.path(), opts) {
                Ok(Swept::Removed) => result.removed += 1,
                Ok(Swept::Kept) | Err(_) => result.kept += 1,
                Ok(Swept::NotADir) => {}
            }
        }
    }
    result
}

// ---- the session ----

/// The OS editor argv for a file: fixed programs, the path as its own element (no shell).
pub fn editor_command<S: BuildHasher>(
    file: &str,
    platform: &str,
    env: &HashMap<String, String, S>,
) -> Vec<String> {
    let argv: Vec<String> = match platform {
        "win32" => vec![system32_exe("notepad.exe", env)],
        "darwin" => vec!["open".into(), "-e".into()],
        _ => vec!["xdg-open".into()],
    };
    argv.into_iter().chain([file.to_owned()]).collect()
}

/// Starts the OS editor and reaps it in the background.
fn open_in_editor(file: &Path, host: &HostEnv) -> io::Result<()> {
    let file = file
        .to_str()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let command_line = editor_command(file, &host.platform, &host.env);
    let (program, args) = command_line
        .split_first()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // The exit status says nothing about the save; waiting only prevents a zombie. A machine out of threads
    // keeps the zombie rather than refusing an editor that is already open.
    let _ = thread::Builder::new()
        .name("lucid-editor-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

/// What drives the save poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a timer or the caller")]
pub enum Ticker {
    /// A background timer.
    Every(Duration),
    /// The caller calls [`FallbackSession::poll`] (TS `ticker` test seam).
    Manual,
}

/// What [`start_fallback`] needs.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct FallbackOptions<'a> {
    /// Where the directory is made.
    pub dir: DirOptions<'a>,
    /// Shown in the file name (sanitized), e.g. the secret's env name.
    pub label: &'a str,
    /// Opens the file for the user; `None` starts the OS editor.
    pub open_editor: Option<OpenEditor<'a>>,
    /// The save poll.
    pub ticker: Ticker,
    /// The watcher's own deadline; the caller's request deadline normally disposes first.
    pub timeout: Duration,
}

impl<'a> FallbackOptions<'a> {
    /// The OS editor, a 500 ms poll and a ten minute deadline.
    pub fn new(label: &'a str, dir: DirOptions<'a>) -> Self {
        FallbackOptions {
            dir,
            label,
            open_editor: None,
            ticker: Ticker::Every(DEFAULT_POLL),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl fmt::Debug for FallbackOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FallbackOptions")
            .field("dir", &self.dir)
            .field("label", &self.label)
            .field("ticker", &self.ticker)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    done: bool,
    /// The file or its folder could not be removed.
    left_behind: bool,
    /// Set when done, taken by the first reader.
    read: Option<FallbackRead>,
    /// Size and mtime at the previous poll.
    seen: Option<(u64, SystemTime)>,
}

struct Shared {
    files: UserOnlyFile,
    state: Mutex<State>,
    settled: Condvar,
}

/// What one look at the file found.
enum Look {
    Wait,
    Empty,
    TooBig,
    Saved(Vec<u8>),
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self, state: &mut State, read: FallbackRead) {
        if state.done {
            return;
        }
        state.done = true;
        // Stricter than the original: the value is still handed over; the caller reads `left_behind`.
        state.left_behind = !self.remove_files();
        state.read = Some(read);
        self.settled.notify_all();
    }

    /// Zeroes and deletes the file and its folder. False when something is still on disk.
    fn remove_files(&self) -> bool {
        // The overwrite is best effort: the folder removal below still takes the file when it fails.
        let _ = wipe_and_delete(&self.files.file);
        match fs::remove_dir_all(&self.files.dir) {
            Ok(()) => true,
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        }
    }

    /// Size, mtime and bytes all come from one open handle.
    fn look(&self, seen: Option<(u64, SystemTime)>) -> (Look, Option<(u64, SystemTime)>) {
        // Not there right now (an editor mid-save): look again.
        let Ok(f) = open_existing(&self.files.file, Access::Read) else {
            return (Look::Wait, seen);
        };
        let Ok(meta) = f.metadata() else {
            return (Look::Wait, seen);
        };
        if !meta.is_file() {
            return (Look::Wait, seen);
        }
        if meta.len() == 0 {
            return (Look::Empty, None);
        }
        if meta.len() > MAX_SECRET_FILE_BYTES {
            return (Look::TooBig, seen);
        }
        let key = Some((
            meta.len(),
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        ));
        if key != seen {
            return (Look::Wait, key); // the save must be stable across two polls
        }
        // One allocation up front, so no copy of the secret is left behind by a regrow.
        let cap = usize::try_from(MAX_SECRET_FILE_BYTES + 1).expect("64 KiB fits usize");
        let mut buf = Vec::with_capacity(cap);
        match f.take(MAX_SECRET_FILE_BYTES + 1).read_to_end(&mut buf) {
            Ok(n) if n == cap => (Look::TooBig, seen),
            Ok(_) => (Look::Saved(buf), seen),
            Err(_) => (Look::Wait, seen),
        }
    }

    fn tick(&self, state: &mut State) {
        if state.done {
            return;
        }
        let (look, seen) = self.look(state.seen);
        state.seen = seen;
        match look {
            Look::Wait | Look::Empty => {}
            Look::TooBig => self.finish(
                state,
                FallbackRead::Refused(
                    "the file is larger than a secret should be, so it was wiped and deleted unread"
                        .into(),
                ),
            ),
            Look::Saved(mut buf) => {
                let text = decode_secret_file(&buf);
                buf.fill(0);
                std::hint::black_box(&buf);
                if js_trim(&text).is_empty() {
                    state.seen = None; // whitespace only: keep waiting for the real paste
                } else {
                    self.finish(state, FallbackRead::Value(text));
                }
            }
        }
    }

    /// The timer thread: polls and enforces the deadline until the session settles.
    fn watch(&self, ticker: Ticker, deadline: Instant) {
        let period = match ticker {
            Ticker::Every(p) => Some(p),
            Ticker::Manual => None,
        };
        let after = |p: Duration| Instant::now().checked_add(p).unwrap_or(deadline);
        let mut next = period.map(after);
        let mut state = self.lock();
        while !state.done {
            let now = Instant::now();
            if now >= deadline {
                self.finish(&mut state, FallbackRead::Closed);
            } else if let (Some(p), Some(at)) = (period, next)
                && now >= at
            {
                self.tick(&mut state);
                next = Some(after(p));
            } else {
                let until = next.map_or(deadline, |at| at.min(deadline));
                state = self
                    .settled
                    .wait_timeout(state, until.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }
}

/// A running fallback. Dropping it disposes it.
pub struct FallbackSession {
    shared: Arc<Shared>,
    timer: Option<JoinHandle<()>>,
}

impl fmt::Debug for FallbackSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The path never reaches the agent, so it stays out of anything that can be logged.
        f.debug_struct("FallbackSession").finish_non_exhaustive()
    }
}

impl FallbackSession {
    /// The file the user edits (shown in the dialog; never sent to the agent).
    pub fn path(&self) -> &Path {
        &self.shared.files.file
    }

    /// One save poll.
    pub fn poll(&self) {
        self.shared.tick(&mut self.shared.lock());
    }

    /// The outcome when settled. The value is handed out once; later calls read [`FallbackRead::Closed`].
    pub fn try_wait(&self) -> Option<FallbackRead> {
        let mut state = self.shared.lock();
        state
            .done
            .then(|| state.read.take().unwrap_or(FallbackRead::Closed))
    }

    /// Blocks until the session settles. The value is handed out once.
    pub fn wait(&self) -> FallbackRead {
        let mut state = self.shared.lock();
        while !state.done {
            state = self
                .shared
                .settled
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.read.take().unwrap_or(FallbackRead::Closed)
    }

    /// True when the settled session could not remove its file or folder, so the typed text may still be on
    /// disk: tell the user to delete [`FallbackSession::path`]. [`FallbackSession::dispose`] and dropping the
    /// session try again.
    pub fn left_behind(&self) -> bool {
        self.shared.lock().left_behind
    }

    /// Stops watching; wipes and deletes whatever is left. Idempotent.
    pub fn dispose(&self) {
        let mut state = self.shared.lock();
        if state.left_behind {
            state.left_behind = !self.shared.remove_files();
        }
        self.shared.finish(&mut state, FallbackRead::Closed);
    }
}

impl Drop for FallbackSession {
    fn drop(&mut self) {
        self.dispose();
        if let Some(timer) = self.timer.take() {
            // The timer exits once the session is done; a panic there has nothing to hand back.
            let _ = timer.join();
        }
    }
}

/// Creates the user-only file, opens it for the user and watches for the save.
///
/// # Errors
/// [`FallbackRefused`] when the file cannot be made user-only or no editor could be started.
pub fn start_fallback(opts: &FallbackOptions<'_>) -> Result<FallbackSession, FallbackRefused> {
    let files = create_user_only_file(opts.label, &opts.dir)?;
    let shared = Arc::new(Shared {
        files,
        state: Mutex::default(),
        settled: Condvar::new(),
    });
    // The session exists before the editor runs, so a refusal or a panic removes the file and folder.
    let mut session = FallbackSession {
        shared,
        timer: None,
    };
    let opened = match opts.open_editor {
        Some(f) => f(session.path()),
        None => open_in_editor(session.path(), &opts.dir.host),
    };
    if opened.is_err() {
        return Err(FallbackRefused::new(
            "no text editor could be opened on this computer",
        ));
    }
    let shared = Arc::clone(&session.shared);
    let now = Instant::now();
    let deadline = now
        .checked_add(opts.timeout)
        .unwrap_or(now + Duration::from_hours(365 * 24));
    let ticker = opts.ticker;
    // Without the thread there is no deadline, so a failure to start it refuses too.
    session.timer = Some(
        thread::Builder::new()
            .name("lucid-secret-fallback".into())
            .spawn(move || shared.watch(ticker, deadline))
            .map_err(|e| FallbackRefused::creating(&e))?,
    );
    Ok(session)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// The window between `wipe_orphan`'s check and its open has no seam in the public API.
    #[test]
    fn a_name_swapped_after_the_check_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("lucid-swap-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).expect("scratch");
        let (orphan, other) = (dir.join("orphan"), dir.join("other"));
        fs::write(&orphan, "orphan").expect("orphan");
        fs::write(&other, "ours").expect("other");
        let checked = fs::symlink_metadata(&orphan).expect("checked");
        fs::remove_file(&orphan).expect("remove");
        std::os::unix::fs::symlink(&other, &orphan).expect("swap");
        wipe_checked(&orphan, &checked, &|_| {}).expect("left alone");
        let kept = fs::read(&other).expect("other");
        fs::remove_dir_all(&dir).expect("cleanup");
        assert_eq!(kept, b"ours");
    }
}
