// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp starts in a folder of LUCID's own (port of `desktop/start_folder.ts`, ADR-0858).
//!
//! Bun reads `.env*`, `bunfig.toml` and `tsconfig.json` from the folder a process starts in, and omp reads
//! `.env` there. So omp starts in the start folder, `<data root>/omp-start`, and is told the project with
//! `--cwd` ([`in_workspace`]). The start folder holds exactly two files, an empty `bunfig.toml` and a
//! `tsconfig.json` with `{}`. [`start_folder`] checks it at every start and makes it again when it is
//! anything else; when it cannot be made, nothing is started.
//!
//! [`start_env`] is the environment of such a start: no `BUN_OPTIONS` from outside, and the user's own
//! values of the names that decide how the agent's commands run, so that omp takes them from the user
//! and not from the project's env files.
//!
//! Paths are text, as in [`crate::repo`], by the rules of this system; [`start_root`] takes those of the
//! platform it is given.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_base::repo_root::join_path;

use crate::repo::Env;

/// The start folder's files and their text.
const FILES: [(&str, &str); 2] = [("bunfig.toml", ""), ("tsconfig.json", "{}\n")];
/// How often the folder is made again before the start gives up.
const ATTEMPTS: usize = 5;
/// What omp reads from its environment and what decides how the agent's commands run or which settings hold.
const USERS_OWN: [&str; 3] = [
    "PI_SHELL_PREFIX",
    "CLAUDE_CODE_SHELL_PREFIX",
    "PI_CONFIG_FILES",
];

/// The variables of one env file, in the order the file names them first.
pub(crate) type Vars = Vec<(String, String)>;

/// Node's `process.platform` of this build.
pub(crate) fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// A character JavaScript counts as white space.
pub(crate) fn is_js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// Whether `a` and `b` name one environment variable: Windows takes a name in any case.
fn same_name(a: &str, b: &str) -> bool {
    a == b || cfg!(windows) && a.eq_ignore_ascii_case(b)
}

/// The value of `name` when it is set and not empty.
fn set<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name)
        .or_else(|| env.iter().find(|(k, _)| same_name(k, name)).map(|(_, v)| v))
        .map(String::as_str)
        .filter(|v| !v.is_empty())
}

/// The value of `name` in an env file when it is not empty.
pub(crate) fn named<'a>(vars: &'a [(String, String)], name: &str) -> Option<&'a str> {
    vars.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The working folder, for a relative path. Empty when it cannot be read.
fn cwd() -> String {
    std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Node's `path.resolve`: `parts` from the last absolute one on, else from `cwd`, with `.`, `..` and
/// doubled or trailing separators taken out, by the rules of this system.
pub fn resolve(cwd: &str, parts: &[&str]) -> String {
    resolve_for(platform(), cwd, parts)
}

/// [`resolve`] by the rules of `platform`.
pub(crate) fn resolve_for(platform: &str, cwd: &str, parts: &[&str]) -> String {
    if platform == "win32" {
        resolve_win32(cwd, parts)
    } else {
        resolve_posix(cwd, parts)
    }
}

fn resolve_posix(cwd: &str, parts: &[&str]) -> String {
    let mut path = String::new();
    for part in parts.iter().rev().chain(std::iter::once(&cwd)) {
        if part.is_empty() {
            continue;
        }
        path = if path.is_empty() {
            (*part).to_owned()
        } else {
            format!("{part}/{path}")
        };
        if part.starts_with('/') {
            break;
        }
    }
    let mut kept: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            name => kept.push(name),
        }
    }
    format!("/{}", kept.join("/"))
}

/// A Windows path's device (`C:` or `\\server\share`, "" for none), whether it starts at a root, and
/// what follows the device.
pub(crate) fn split_win32(path: &str) -> (&str, bool, &str) {
    let sep = |c: char| c == '/' || c == '\\';
    let bytes = path.as_bytes();
    if let Some(named) = path.strip_prefix(sep).and_then(|p| p.strip_prefix(sep)) {
        if let Some(server) = named.find(sep).filter(|&n| n > 0) {
            let share = &named[server + 1..];
            let length = share.find(sep).unwrap_or(share.len());
            if length > 0 {
                let (device, rest) = path.split_at(2 + server + 1 + length);
                return (device, true, rest);
            }
        }
    } else if bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':') {
        let (device, rest) = path.split_at(2);
        return (device, rest.starts_with(sep), rest);
    }
    ("", path.starts_with(sep), path)
}

/// Node's `path.win32.resolve`. A part on another drive than the one already named counts as none; the
/// folder Windows keeps for each drive is not looked at.
fn resolve_win32(cwd: &str, parts: &[&str]) -> String {
    let mut device = String::new();
    let mut rooted = false;
    let mut tails = Vec::new();
    for part in parts.iter().rev().copied().chain([cwd]) {
        if part.is_empty() {
            continue;
        }
        let (own, root, rest) = split_win32(part);
        if !own.is_empty() {
            let own = own.replace('/', "\\");
            if device.is_empty() {
                device = own;
            } else if !own.eq_ignore_ascii_case(&device) {
                continue;
            }
        }
        if !rooted {
            tails.push(rest);
            rooted = root;
        }
        if rooted && !device.is_empty() {
            break;
        }
    }
    let mut kept: Vec<&str> = Vec::new();
    for segment in tails.iter().rev().flat_map(|t| t.split(['/', '\\'])) {
        match segment {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            name => kept.push(name),
        }
    }
    format!("{device}\\{}", kept.join("\\"))
}

/// Node's `path.isAbsolute` of `platform`.
pub(crate) fn is_absolute(platform: &str, path: &str) -> bool {
    match path.as_bytes() {
        [b'/', ..] => true,
        [b'\\', ..] => platform == "win32",
        [drive, b':', b'/' | b'\\', ..] => platform == "win32" && drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// `path.join` of `platform`, for parts of which the first is absolute.
fn join_for(platform: &str, parts: &[&str]) -> String {
    if platform == "win32" {
        resolve_win32("", &[&parts.join("\\")])
    } else {
        join_path(parts)
    }
}

/// A path that Windows' `canonicalize` gave, without its `\\?\` form, as `realpathSync` names it.
pub(crate) fn plain(path: String) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = path.strip_prefix(r"\\?\") {
        local.to_owned()
    } else {
        path
    }
}

/// The absolute `path` with its links followed, as far as it is there; the rest stays as named.
pub(crate) fn real_path(path: &str) -> String {
    for there in Path::new(path).ancestors() {
        if let Ok(real) = fs::canonicalize(there) {
            let rest = path[there.as_os_str().len()..].trim_start_matches(std::path::is_separator);
            let real = plain(real.to_string_lossy().into_owned());
            return if rest.is_empty() {
                real
            } else {
                join_path(&[&real, rest])
            };
        }
    }
    path.to_owned()
}

/// Is the absolute `path` the folder `dir` or in it? Windows compares without regard to case.
fn lies_in(platform: &str, path: &str, dir: &str) -> bool {
    if platform != "win32" {
        return path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    }
    let (path, dir) = (path.to_lowercase(), dir.to_lowercase());
    path.strip_prefix(&dir)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
}

/// Where the start folder lives: the app's data root (`LUCID_DATA_ROOT`), else LUCID's folder in the
/// user's configuration folder. A data root that is not absolute, or that lies in `~/.omp` (which a
/// contained agent may write), is not used. As in the TypeScript, `\` also ends the first name below
/// `~/.omp`, so a name there that begins `..\` counts as outside, and a link check then refuses it.
pub fn start_root(env: &Env, home: &str, platform: &str) -> String {
    let absolute = |name: &str| set(env, name).filter(|d| is_absolute(platform, d));
    if let Some(given) = absolute("LUCID_DATA_ROOT") {
        let cwd = cwd();
        let given = resolve_for(platform, &cwd, &[given]);
        let omp = resolve_for(platform, &cwd, &[home, ".omp"]);
        if !lies_in(platform, &given, &omp)
            || platform != "win32" && given[omp.len()..].starts_with("/..\\")
        {
            return given;
        }
    }
    let or = |name: &str, fallback: &[&str]| {
        absolute(name).map_or_else(|| join_for(platform, fallback), str::to_owned)
    };
    let base = match platform {
        "win32" => or("LOCALAPPDATA", &[home, "AppData", "Local"]),
        "darwin" => join_path(&[home, "Library", "Application Support"]),
        _ => or("XDG_CONFIG_HOME", &[home, ".config"]),
    };
    join_for(platform, &[&base, "LucidAgentIDE"])
}

/// [`start_root`], refused when a link leads it into `~/.omp`. Another folder is not taken in its place:
/// the TypeScript starts in the one named, and refuses when that one cannot be used.
fn data_root(env: &Env, home: &str, platform: &str) -> Result<String, StartFolderError> {
    let root = start_root(env, home, platform);
    let omp = join_path(&[home, ".omp"]);
    if lies_in(platform, &real_path(&root), &real_path(&omp)) {
        return Err(StartFolderError(format!(
            "LUCID did not start the agent: its data folder {root} leads into {omp}, which the agent may write. Set LUCID_DATA_ROOT to a folder outside it."
        )));
    }
    Ok(root)
}

/// Why nothing was started: the start folder, a file of LUCID's own that a start needs
/// ([`crate::omp_launch::omp_launch`]), or a project that names what only the user may name. The text is
/// for the user, so callers print it instead of "omp is missing".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFolderError(String);

impl StartFolderError {
    pub(crate) fn new(message: String) -> Self {
        Self(message)
    }
}

impl fmt::Display for StartFolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StartFolderError {}

fn no_folder(dir: &str, cause: Option<&io::Error>) -> StartFolderError {
    let why = cause.map(|e| format!(" ({e})")).unwrap_or_default();
    StartFolderError(format!(
        "LUCID could not make its start folder {dir}, so nothing was started{why}"
    ))
}

/// Is the folder the user's own and closed to others?
#[cfg(unix)]
fn own_and_closed(dir: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    dir.uid() == rustix::process::getuid().as_raw() && dir.mode() & 0o777 == 0o700
}

#[cfg(not(unix))]
fn own_and_closed(_dir: &fs::Metadata) -> bool {
    true
}

/// Is the file the folder owner's, with one name only, and not writable by others?
#[cfg(unix)]
fn owners_only_name(_path: &str, file: &fs::Metadata, dir: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    file.nlink() == 1 && file.uid() == dir.uid() && file.mode() & 0o022 == 0
}

/// Windows: one name only. There are no modes to ask.
#[cfg(windows)]
fn owners_only_name(path: &str, _file: &fs::Metadata, _dir: &fs::Metadata) -> bool {
    lucid_base::atomic_file::link_count(Path::new(path)).is_ok_and(|n| n == 1)
}

/// Is the folder `root` (a real path), which holds the start folder, the user's own, with no one else
/// allowed to write to it, and is each folder above it safe too: the user's or the system's, and closed
/// to others or sticky? Someone who can write to one of them could put another start folder there
/// between the check and the start.
#[cfg(unix)]
fn users_alone(root: &str) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let me = rustix::process::getuid().as_raw();
    for (up, folder) in Path::new(root).ancestors().enumerate() {
        let meta = fs::metadata(folder)?;
        let (own, open) = (meta.uid() == me, meta.mode() & 0o022);
        let safe = if up == 0 {
            own && open == 0
        } else {
            (own || meta.uid() == 0) && (open == 0 || meta.mode() & 0o1000 != 0)
        };
        if safe {
            continue;
        }
        let folder = folder.display();
        let fix = match open {
            _ if !own => String::new(),
            0o020 => format!("; to fix it, run: chmod g-w '{folder}'"),
            0o002 => format!("; to fix it, run: chmod o-w '{folder}'"),
            _ => format!("; to fix it, run: chmod go-w '{folder}'"),
        };
        return Err(io::Error::other(if up == 0 {
            format!(
                "the folder {folder} is not yours alone: it must be your own, and no one else may write to it{fix}"
            )
        } else {
            format!(
                "the folder {folder}, which holds it, is not safe from others: it must be yours or the system's, and no one else may write to it{fix}"
            )
        }));
    }
    Ok(())
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "Linux and macOS can refuse")]
fn users_alone(_root: &str) -> io::Result<()> {
    Ok(())
}

/// Are `names`, as reading a folder lists them, exactly those of [`FILES`]? A disk that does not tell
/// upper from lower case also answers to a name it does not list.
fn are_the_files(names: &[OsString]) -> bool {
    names.len() == FILES.len()
        && FILES
            .iter()
            .all(|(file, _)| names.iter().any(|n| n == file))
}

/// Is `dir` the start folder as LUCID makes it: a real folder, the user's own and closed to others, with
/// its files only? Anything that cannot be read is a no.
fn intact(dir: &str) -> bool {
    let check = || -> io::Result<bool> {
        let d = fs::symlink_metadata(dir)?;
        if !d.is_dir() || !own_and_closed(&d) {
            return Ok(false);
        }
        let names = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        if !are_the_files(&names) {
            return Ok(false);
        }
        for (name, text) in FILES {
            let path = join_path(&[dir, name]);
            let f = fs::symlink_metadata(&path)?;
            let same_size = usize::try_from(f.len()).is_ok_and(|n| n == text.len());
            if !f.is_file() || !same_size || !owners_only_name(&path, &f, &d) {
                return Ok(false);
            }
            if fs::read(&path)? != text.as_bytes() {
                return Ok(false);
            }
        }
        Ok(true)
    };
    check().unwrap_or(false)
}

/// What makes a folder for the user alone.
#[cfg(unix)]
fn dir_builder() -> fs::DirBuilder {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder
}

#[cfg(not(unix))]
fn dir_builder() -> fs::DirBuilder {
    fs::DirBuilder::new()
}

/// A new empty folder beside `dir`, for the user alone whatever the umask is.
fn fresh_beside(dir: &str) -> io::Result<String> {
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let n = N.fetch_add(1, Ordering::Relaxed);
    let fresh = format!("{dir}-{:x}-{nanos:x}-{n}", std::process::id());
    // Fails when the name is taken: a folder someone else made is never used.
    dir_builder().create(&fresh)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(0o700))?;
    }
    Ok(fresh)
}

/// Write a file that is not there yet.
fn write_new(path: &str, text: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Remove whatever `path` names. A link is removed, not followed; nothing there is fine.
fn remove(path: &str) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        // Windows removes a link to a folder as a folder.
        Ok(_) => fs::remove_file(path).or_else(|e| {
            if cfg!(windows) {
                fs::remove_dir(path)
            } else {
                Err(e)
            }
        }),
    }
}

/// Put a new start folder at `dir`. It is made beside `dir` and renamed, so a start in another process
/// never sees a half-made one.
fn remake(dir: &str) -> io::Result<()> {
    let fresh = fresh_beside(dir)?;
    let made = FILES
        .iter()
        .try_for_each(|(name, text)| write_new(&join_path(&[&fresh, name]), text))
        .and_then(|()| remove(dir))
        .and_then(|()| fs::rename(&fresh, dir));
    if made.is_err() {
        // Another process put its own there first, or `dir` cannot be removed.
        let _ = fs::remove_dir_all(&fresh);
    }
    made
}

/// The start folder `<root>/omp-start`, checked now and made again when it is not intact.
///
/// # Errors
/// [`StartFolderError`] when `root` is not absolute, when it or a folder above it is not safe from
/// others, or when the folder cannot be made: the caller starts nothing.
pub fn start_folder(root: &str) -> Result<String, StartFolderError> {
    let named = join_path(&[root, "omp-start"]);
    // A relative root would be taken from the working folder, which is the project's.
    if !Path::new(root).is_absolute() {
        let cause = io::Error::other("its path is not absolute");
        return Err(no_folder(&named, Some(&cause)));
    }
    let real = dir_builder()
        .recursive(true)
        .create(root)
        .and_then(|()| fs::canonicalize(root))
        .and_then(|real| {
            real.into_os_string()
                .into_string()
                .map(plain)
                .map_err(|_| io::Error::other("its path is not Unicode"))
        })
        .and_then(|real| users_alone(&real).map(|()| real))
        .map_err(|e| no_folder(&named, Some(&e)))?;
    let dir = join_path(&[&real, "omp-start"]);
    let mut last = None;
    for _ in 0..ATTEMPTS {
        if intact(&dir) {
            return Ok(dir);
        }
        if let Err(e) = remake(&dir) {
            last = Some(e);
        }
    }
    if intact(&dir) {
        return Ok(dir);
    }
    Err(no_folder(&dir, last.as_ref()))
}

/// The empty config for Bun's `--config` in the start folder `start`: a real file, not the null device.
pub fn start_bunfig(start: &str) -> String {
    join_path(&[start, "bunfig.toml"])
}

/// The empty config for Bun's `--tsconfig-override` in the start folder `start`.
pub fn start_tsconfig(start: &str) -> String {
    join_path(&[start, "tsconfig.json"])
}

/// The home folder of this process, as the system names it. Empty when it names none.
fn system_home() -> String {
    std::env::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The name of the variable that holds the home folder.
const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// The home folder of a program started with `env`: `HOME`, else the one the system names.
pub fn user_home(env: &Env) -> String {
    set(env, HOME).map_or_else(system_home, str::to_owned)
}

/// Refuses a home folder or an omp agent folder (`PI_CODING_AGENT_DIR`, from `env` or from the user's env
/// files) that is not absolute: the user's own settings would be looked for from the working folder,
/// which is the project's.
fn assert_own_folders(env: &Env) -> Result<(), StartFolderError> {
    let home = user_home(env);
    let name = if !Path::new(&home).is_absolute() {
        HOME
    } else if !Path::new(&omp_folders(env, &home).coding_agent_dir).is_absolute() {
        "PI_CODING_AGENT_DIR"
    } else {
        return Ok(());
    };
    Err(StartFolderError(format!(
        "LUCID did not start the agent: {name} is not an absolute path, so which settings are yours is not certain. Set it to an absolute path, or take it out."
    )))
}

/// Bun's reader of env files (`util.parseEnv`, Bun 1.4.4 and 1.5.0 `src/dotenv/env_loader.rs`), without
/// its filling in of `$NAME`.
struct EnvParser<'a> {
    src: &'a [u8],
    pos: usize,
}

/// The bytes Bun's reader skips as white space.
const SPACE: &[u8] = b"\t\x0B\x0C \n\r";

impl<'a> EnvParser<'a> {
    fn skip_line(&mut self) {
        self.pos = self.src[self.pos..]
            .iter()
            .position(|c| matches!(c, b'\n' | b'\r'))
            .map_or(self.src.len(), |i| self.pos + i + 1);
    }

    fn skip_spaces(&mut self) {
        self.pos += self.src[self.pos..]
            .iter()
            .take_while(|c| SPACE.contains(c))
            .count();
    }

    /// The name at the position, which something follows; the position moves past it and the white
    /// space after it.
    fn name(&mut self) -> Option<&'a [u8]> {
        let start = self.pos;
        let end = start
            + self.src[start..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
                .count();
        if start == end || end == self.src.len() {
            return None;
        }
        self.pos = end;
        self.skip_spaces();
        Some(&self.src[start..end])
    }

    /// Is `=`, or `:` and white space, at the position? The position moves past it.
    fn sign(&mut self) -> bool {
        let after_colon = self.src.get(self.pos + 1);
        match self.src.get(self.pos) {
            Some(b'=') => self.pos += 1,
            Some(b':') if after_colon.is_some_and(|c| SPACE.contains(c)) => self.pos += 2,
            _ => return false,
        }
        true
    }

    /// The name before `=` or `: `, with the position after that sign. The word `export` and white space
    /// may come before the name. `None`, with the position at the line's first word, when the line
    /// names nothing.
    fn key(&mut self) -> Option<&'a [u8]> {
        self.skip_spaces();
        let start = self.pos;
        if let Some(name) = self.name() {
            let spaced = name.len() < self.pos - start;
            if spaced && name == b"export" {
                let word = self.pos;
                if let Some(key) = self.name()
                    && self.sign()
                {
                    return Some(key);
                }
                self.pos = word;
            }
            if self.sign() {
                return Some(name);
            }
        }
        self.pos = start;
        None
    }

    /// The text between the quote at the position and the next one that no backslash precedes; the rest
    /// of that line is skipped. `None` when the quote is not closed.
    fn quoted(&mut self, quote: u8) -> Option<Vec<u8>> {
        let start = self.pos + 1;
        let mut end = start;
        while end < self.src.len() {
            match self.src[end] {
                b'\\' => end += 1,
                c if c == quote => {
                    self.pos = end + 1;
                    self.skip_line();
                    return Some(unquoted(&self.src[start..end], quote));
                }
                _ => {}
            }
            end += 1;
        }
        None
    }

    fn value(&mut self) -> String {
        let start = self.pos;
        self.skip_spaces();
        let Some(&first) = self.src.get(self.pos) else {
            return String::new();
        };
        if matches!(first, b'`' | b'"' | b'\'')
            && let Some(text) = self.quoted(first)
        {
            return lossy(&text);
        }
        let end = start
            + self.src[start..]
                .iter()
                .take_while(|c| !matches!(c, b'#' | b'\r' | b'\n'))
                .count();
        self.pos = end;
        let plain = &self.src[start..end];
        let from = plain
            .iter()
            .position(|c| !SPACE.contains(c))
            .unwrap_or(plain.len());
        let to = plain
            .iter()
            .rposition(|c| !SPACE.contains(c))
            .map_or(from, |i| i + 1);
        lossy(&plain[from..to])
    }
}

/// The text of a quoted value: `\n` and `\r` are line ends between double quotes only, and a line end of
/// the file is `\n`.
fn unquoted(inner: &[u8], quote: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        match inner[i] {
            b'\\' if quote == b'"' => {
                match inner.get(i + 1) {
                    Some(b'n') => out.push(b'\n'),
                    Some(b'r') => out.push(b'\r'),
                    Some(&c) => out.extend([b'\\', c]),
                    None => out.push(b'\\'),
                }
                i += 1;
            }
            b'\r' => {
                if inner.get(i + 1) != Some(&b'\n') {
                    out.push(b'\n');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// The variables `text` sets, as Bun's `util.parseEnv` reads them. A name set twice has its last value.
fn parse_env(text: &str) -> Vars {
    let src = text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes();
    let mut parser = EnvParser { src, pos: 0 };
    let mut vars = Vars::new();
    while parser.pos < src.len() {
        let Some(key) = parser.key() else {
            parser.skip_line();
            continue;
        };
        let key = lossy(key);
        let value = parser.value();
        match vars.iter_mut().find(|(k, _)| *k == key) {
            Some(var) => var.1 = value,
            None => vars.push((key, value)),
        }
    }
    vars
}

/// What the TypeScript fills in for a name that every JavaScript object answers to and the file does not
/// set: the text of what its object of the file's variables inherits.
fn inherited(name: &str) -> Option<String> {
    let function = match name {
        "constructor" => "Object",
        "__proto__" => return Some("[object Object]".to_owned()),
        "__defineGetter__"
        | "__defineSetter__"
        | "__lookupGetter__"
        | "__lookupSetter__"
        | "hasOwnProperty"
        | "isPrototypeOf"
        | "propertyIsEnumerable"
        | "toLocaleString"
        | "toString"
        | "valueOf" => name,
        _ => return None,
    };
    Some(format!("function {function}() {{ [native code] }}"))
}

/// `value` with each `$NAME` and `${NAME}` filled in: from the file's own variables, else what every
/// JavaScript object answers to that name ([`inherited`]), else from `env`, else with nothing.
fn filled(value: &str, own: &[(String, String)], env: &Env) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(at) = value[from..].find('$').map(|i| from + i) {
        let braced = bytes.get(at + 1) == Some(&b'{');
        let start = at + 1 + usize::from(braced);
        let stop = start
            + bytes[start..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                .count();
        let end = match (start < stop, braced) {
            (false, _) => None,
            (true, false) => Some(stop),
            (true, true) => (bytes.get(stop) == Some(&b'}')).then_some(stop + 1),
        };
        let Some(end) = end else {
            from = at + 1;
            continue;
        };
        let name = &value[start..stop];
        let found = own
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| Cow::Borrowed(v.as_str()))
            .or_else(|| inherited(name).map(Cow::Owned))
            .or_else(|| env.get(name).map(|v| Cow::Borrowed(v.as_str())));
        out.push_str(&value[copied..at]);
        out.push_str(found.as_deref().unwrap_or_default());
        (copied, from) = (end, end);
    }
    out.push_str(&value[copied..]);
    out
}

/// The variables an env file sets, with the names in them filled in. A file that is not there, is not a
/// plain file or cannot be read sets none.
pub(crate) fn env_file(file: &str, env: &Env) -> Vars {
    if !fs::metadata(file).is_ok_and(|m| m.is_file()) {
        return Vars::new();
    }
    let Ok(bytes) = fs::read(file) else {
        return Vars::new();
    };
    let own = parse_env(&String::from_utf8_lossy(&bytes));
    own.iter()
        .map(|(k, v)| (k.clone(), filled(v, &own, env)))
        .collect()
}

/// The `.env` of each of the user's own folders `dirs`. A folder that is not absolute, as under a home
/// folder that is not, would be read from the working folder, which is the project's: it sets nothing.
fn users_files(dirs: [&str; 3], env: &Env) -> [Vars; 3] {
    dirs.map(|dir| {
        if Path::new(dir).is_absolute() {
            env_file(&join_path(&[dir, ".env"]), env)
        } else {
            Vars::new()
        }
    })
}

/// The variables of the user's own env files as omp looks for them in a start with `env`: the `.env` of the
/// agent folder, of omp's folder and of the home folder, in omp's order (`userEnvFiles`).
pub(crate) fn users_env_files(env: &Env, home: &str) -> [Vars; 3] {
    let first = join_path(&[home, set(env, "PI_CONFIG_DIR").unwrap_or(".omp")]);
    let agent = set(env, "PI_CODING_AGENT_DIR")
        .map_or_else(|| join_path(&[&first, "agent"]), str::to_owned);
    users_files([&agent, &first, home], env)
}

/// Where omp keeps the user's settings, as omp itself finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmpFolders {
    /// `PI_CONFIG_DIR`: omp's folder, relative to the home folder.
    pub config_dir: String,
    /// `PI_CODING_AGENT_DIR`: the agent folder of the default profile.
    pub coding_agent_dir: String,
    /// `OMP_PROFILE`: the active profile.
    pub profile: String,
    /// The agent folder of the active profile.
    pub agent_dir: String,
}

/// omp's folders for a start with `env`: what the user set for this start, else in one of the user's own
/// env files (the agent folder's, omp's folder's, the home folder's, in omp's order), else omp's default.
pub fn omp_folders(env: &Env, home: &str) -> OmpFolders {
    let files = users_env_files(env, home);
    let from = |name: &str| {
        files.iter().find_map(|f| {
            named(f, &format!("PI_{name}")).or_else(|| named(f, &format!("OMP_{name}")))
        })
    };
    let config_dir = set(env, "PI_CONFIG_DIR")
        .or_else(|| from("CONFIG_DIR"))
        .unwrap_or(".omp")
        .to_owned();
    let root = join_path(&[home, &config_dir]);
    // An empty profile would leave it open: it counts as none.
    let profile = env
        .get("OMP_PROFILE")
        .or_else(|| env.get("PI_PROFILE"))
        .map(|p| p.trim_matches(is_js_space))
        .filter(|p| !p.is_empty())
        .or_else(|| {
            files
                .iter()
                .find_map(|f| named(f, "OMP_PROFILE").or_else(|| named(f, "PI_PROFILE")))
        })
        .unwrap_or("default")
        .to_owned();
    let coding_agent_dir = set(env, "PI_CODING_AGENT_DIR")
        .or_else(|| from("CODING_AGENT_DIR"))
        .map_or_else(|| join_path(&[&root, "agent"]), str::to_owned);
    let agent_dir = if profile == "default" {
        coding_agent_dir.clone()
    } else {
        join_path(&[&root, "profiles", &profile, "agent"])
    };
    OmpFolders {
        config_dir,
        coding_agent_dir,
        profile,
        agent_dir,
    }
}

/// The user's own values of [`USERS_OWN`]: from the environment, else from the user's env files, as omp
/// reads them.
fn users_own(env: &Env) -> Vec<(&'static str, String)> {
    let home = user_home(env);
    let folders = omp_folders(env, &home);
    let omp = join_path(&[&home, &folders.config_dir]);
    let files = users_files([&folders.agent_dir, &omp, &home], env);
    USERS_OWN
        .into_iter()
        .filter_map(|name| {
            let other = name
                .strip_prefix("PI_")
                .map_or_else(|| name.to_owned(), |rest| format!("OMP_{rest}"));
            set(env, name)
                .or_else(|| {
                    files
                        .iter()
                        .find_map(|f| named(f, &other).or_else(|| named(f, name)))
                })
                .map(|value| (name, value.to_owned()))
        })
        .collect()
}

/// Refuses a project `dir` whose env file sets `PI_SHELL_PREFIX`, `CLAUDE_CODE_SHELL_PREFIX` or
/// `PI_CONFIG_FILES` (also spelled `OMP_`) while the user does not. omp fills a
/// name that is unset or empty from there, unless it runs on LUCID's Bun with its flags
/// ([`crate::omp_launch::omp_session_launch`]).
///
/// # Errors
/// [`StartFolderError`] that names the file and the line's name, or the variable when the home folder or
/// omp's agent folder is not absolute.
pub fn assert_no_project_values(
    dir: &str,
    env: &Env,
    platform: &str,
) -> Result<(), StartFolderError> {
    assert_own_folders(env)?;
    let own = users_own(env);
    let mode = format!(".env.{}", set(env, "NODE_ENV").unwrap_or("development"));
    let mode_local = format!("{mode}.local");
    for file in [".env", &mode, ".env.local", &mode_local] {
        let path = join_path(&[dir, file]);
        for (key, value) in env_file(&path, env) {
            let cased = if platform == "win32" {
                key.to_uppercase()
            } else {
                key.clone()
            };
            let name = cased
                .strip_prefix("OMP_")
                .map_or_else(|| cased.clone(), |rest| format!("PI_{rest}"));
            let users = USERS_OWN.contains(&name.as_str());
            if !value.is_empty() && users && !own.iter().any(|(n, _)| *n == name) {
                return Err(StartFolderError(format!(
                    "LUCID did not start the agent: the project's file {path} sets {key}, which decides how the agent's commands run. Take that line out, or set {name} in your own environment."
                )));
            }
        }
    }
    Ok(())
}

/// The environment for a program LUCID starts: a `BUN_OPTIONS` from outside is not passed on, and the
/// user's values of the names [`assert_no_project_values`] guards are named, so that omp takes them
/// from the user.
pub fn start_env(env: &Env) -> Env {
    let mut out = env.clone();
    out.extend(users_own(env).into_iter().map(|(k, v)| (k.to_owned(), v)));
    out.retain(|name, _| !same_name(name, "BUN_OPTIONS"));
    out
}

/// The working folder and environment of a start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The start folder.
    pub cwd: String,
    /// The environment ([`start_env`]).
    pub env: Env,
}

/// The working folder and environment of a start with `env`. `root`: the data root, for a caller that
/// is not told it by its environment; else [`start_root`] of `env` and the user's home folder.
///
/// # Errors
/// [`StartFolderError`] when the start folder cannot be made, when the home folder or omp's agent folder
/// is not absolute, or when the data root leads into `~/.omp`.
pub fn lucid_start(env: &Env, root: Option<&str>) -> Result<Start, StartFolderError> {
    assert_own_folders(env)?;
    let cwd = match root {
        Some(root) => start_folder(root)?,
        None => start_folder(&data_root(env, &system_home(), platform())?)?,
    };
    Ok(Start {
        cwd,
        env: start_env(env),
    })
}

/// How many leading entries of `args` belong to Bun: its flags and the script they start
/// ([`crate::omp_launch::omp_launch_argv`]), 0 when `args` are the program's own.
pub fn head_length<S: AsRef<str>>(args: &[S]) -> usize {
    if !args
        .first()
        .is_some_and(|a| a.as_ref().starts_with("--config="))
    {
        return 0;
    }
    let mut i = 1;
    while let Some(flag) = args
        .get(i)
        .map(AsRef::as_ref)
        .filter(|a| a.starts_with("--"))
    {
        i += if flag == "--preload" { 2 } else { 1 };
    }
    (i + 1).min(args.len())
}

/// omp's arguments with the folder it works in, always absolute: omp would take a relative one from the
/// start folder. One the arguments already name is kept, relative to `workspace`. `cwd` is the folder
/// the user is in, which a relative `workspace` is taken from.
pub fn in_workspace<S: AsRef<str>>(args: &[S], workspace: &str, cwd: &str) -> Vec<String> {
    fn text<S: AsRef<str>>(part: &[S]) -> impl Iterator<Item = String> + '_ {
        part.iter().map(|a| a.as_ref().to_owned())
    }
    let flag = "--cwd".to_owned();
    let named = args.iter().map(AsRef::as_ref).position(|a| {
        a.strip_prefix("--cwd")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
    });
    if let Some(i) = named {
        let joined = args[i].as_ref().strip_prefix("--cwd=");
        let dir = joined.or_else(|| args.get(i + 1).map(AsRef::as_ref));
        let rest = (i + if joined.is_some() { 1 } else { 2 }).min(args.len());
        return text(&args[..i])
            .chain([flag])
            .chain(dir.map(|dir| resolve(cwd, &[workspace, dir])))
            .chain(text(&args[rest..]))
            .collect();
    }
    let at = head_length(args);
    // A subcommand stays first.
    let first = at + usize::from(args.get(at).is_some_and(|a| a.as_ref() == "acp"));
    text(&args[..first])
        .chain([flag, resolve(cwd, &[workspace])])
        .chain(text(&args[first..]))
        .collect()
}

/// The folders omp may work in with `args`: the workspace, and each folder a `--cwd` of `args` names,
/// taken from the workspace as [`in_workspace`] takes it. All absolute.
pub fn work_folders<S: AsRef<str>>(args: &[S], workspace: &str, cwd: &str) -> Vec<String> {
    let mut folders = vec![resolve(cwd, &[workspace])];
    let mut rest = args.iter().map(AsRef::as_ref);
    while let Some(arg) = rest.next() {
        let dir = if arg == "--cwd" {
            rest.next()
        } else {
            arg.strip_prefix("--cwd=")
        };
        folders.extend(dir.map(|dir| resolve(cwd, &[workspace, dir])));
    }
    folders
}

/// Folders and the golden file for the tests of the start of omp.
#[cfg(test)]
#[cfg(unix)]
pub(crate) mod testing {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::Value;

    use crate::repo::Env;

    /// A fresh folder under the temp folder, named by its real path, removed when dropped.
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("lucid-cli-start-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch folder");
            Self(dir.canonicalize().expect("scratch folder"))
        }

        pub(crate) fn root(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }

        pub(crate) fn path(&self, rel: &str) -> String {
            self.0.join(rel).to_string_lossy().into_owned()
        }

        /// A folder at `rel`.
        pub(crate) fn dir(&self, rel: &str) -> String {
            std::fs::create_dir_all(self.0.join(rel)).expect("folder");
            self.path(rel)
        }

        /// A file at `rel` with `text` and `mode`.
        pub(crate) fn file(&self, rel: &str, text: &str, mode: u32) -> String {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("folder");
            std::fs::write(&p, text).expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).expect("mode");
            self.path(rel)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// `native/fixtures/lucid-cli/start.json`, which the TypeScript wrote, with `<T>` read as `root`.
    pub(crate) fn golden(root: &str) -> Value {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/lucid-cli/start.json"
        );
        let text = std::fs::read_to_string(file).expect("start.json");
        serde_json::from_str(&text.replace("<T>", root)).expect("start.json is JSON")
    }

    pub(crate) fn strings(list: &Value) -> Vec<String> {
        let list = list.as_array().expect("a list");
        list.iter()
            .map(|s| s.as_str().expect("text").to_owned())
            .collect()
    }

    pub(crate) fn env_of(object: &Value) -> Env {
        let object = object.as_object().expect("an object");
        object
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().expect("text").to_owned()))
            .collect()
    }
}

/// The path rules of Windows, which need no Windows to be checked. The expected paths are those of
/// Node's `path.win32`.
#[cfg(test)]
mod windows_paths {
    use super::*;

    #[test]
    fn a_path_is_resolved_as_path_win32_resolves_it() {
        for (cwd, parts, want) in [
            (
                r"C:\repo",
                &[r"C:\Users\bob\AppData"][..],
                r"C:\Users\bob\AppData",
            ),
            (r"C:\repo", &["D:/data/../x/"], r"D:\x"),
            (r"C:\repo", &["data", "./a"], r"C:\repo\data\a"),
            (r"C:\repo", &[r"\tools"], r"C:\tools"),
            (r"C:\repo", &[r"c:sub"], r"c:\repo\sub"),
            (r"C:\repo", &["D:sub"], r"D:\sub"),
            (r"C:\repo", &[r"\\srv\share\d\..\e"], r"\\srv\share\e"),
            (r"C:\repo", &["//srv/share"], r"\\srv\share\"),
            (r"C:\repo", &[r"C:\.."], r"C:\"),
        ] {
            assert_eq!(resolve_for("win32", cwd, parts), want, "{parts:?}");
        }
    }

    #[test]
    fn the_start_root_of_windows_is_the_data_root_unless_it_is_relative_or_in_the_omp_folder() {
        let home = r"C:\Users\bob";
        let local = r"C:\Users\bob\AppData\Local\LucidAgentIDE";
        let root = |name: &str, value: &str| {
            let env = Env::from([(name.to_owned(), value.to_owned())]);
            start_root(&env, home, "win32")
        };
        let given = r"C:\Users\bob\AppData\Roaming\LucidAgentIDE";
        assert_eq!(root("LUCID_DATA_ROOT", given), given);
        assert_eq!(root("LUCID_DATA_ROOT", "data"), local);
        assert_eq!(root("LUCID_DATA_ROOT", r"c:\users\BOB\.OMP\x"), local);
        assert_eq!(
            root("LUCID_DATA_ROOT", r"C:\Users\bob\.ompx"),
            r"C:\Users\bob\.ompx"
        );
        assert_eq!(root("LOCALAPPDATA", "E:/cfg/"), r"E:\cfg\LucidAgentIDE");
    }

    #[test]
    fn the_long_form_of_a_windows_path_is_taken_off() {
        assert_eq!(plain(r"\\?\C:\a".to_owned()), r"C:\a");
        assert_eq!(plain(r"\\?\UNC\srv\share\a".to_owned()), r"\\srv\share\a");
        assert_eq!(plain("/a/b".to_owned()), "/a/b");
    }
}

// The paths, modes and owners of these tests are those of Linux and macOS.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::testing::{Scratch, env, env_of, golden, strings};
    use super::*;

    fn mode(path: &str) -> u32 {
        fs::metadata(path).expect("there").permissions().mode() & 0o777
    }

    fn chmod(path: &str, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
    }

    fn names(dir: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("folder")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The start-folder rule (`expectStartFolder` of `desktop/start_folder.test.ts`).
    fn expect_start_folder(cwd: &str, outside: &[&str]) {
        for folder in outside {
            assert!(
                !Path::new(cwd).starts_with(folder),
                "{cwd} lies in {folder}"
            );
        }
        let real = fs::symlink_metadata(cwd).expect("there").is_dir();
        assert!(real, "{cwd} is not a real folder");
        assert_eq!(mode(cwd), 0o700, "{cwd} is open to others");
        let files = ["bunfig.toml", "tsconfig.json"];
        assert_eq!(names(cwd), files, "{cwd} holds something else");
        let bunfig = fs::read(start_bunfig(cwd)).expect("bunfig");
        assert_eq!(bunfig, b"", "bunfig.toml is not empty");
        let tsconfig = fs::read_to_string(start_tsconfig(cwd)).expect("tsconfig");
        let parsed: serde_json::Value = serde_json::from_str(&tsconfig).expect("JSON");
        assert_eq!(
            parsed,
            serde_json::json!({}),
            "tsconfig.json sets something"
        );
    }

    #[test]
    fn env_files_read_as_buns_parse_env_reads_them() {
        let golden = golden("/t");
        let cases = golden["parse_env"].as_array().expect("cases");
        assert!(cases.len() > 60, "the golden file holds the cases");
        for case in cases {
            let text = case["text"].as_str().expect("text");
            let want: Vars = case["out"]
                .as_array()
                .expect("out")
                .iter()
                .map(|pair| {
                    let pair = strings(pair);
                    (pair[0].clone(), pair[1].clone())
                })
                .collect();
            assert_eq!(parse_env(text), want, "{text:?}");
        }
    }

    #[test]
    fn the_start_root_is_the_data_root_unless_it_is_relative_or_in_the_omp_folder() {
        let golden = golden("/t");
        let cases = golden["start_root"].as_array().expect("cases");
        assert!(cases.len() > 10, "the golden file holds the cases");
        for case in cases {
            let (home, platform) = (case["home"].as_str(), case["platform"].as_str());
            let got = start_root(
                &env_of(&case["env"]),
                home.expect("home"),
                platform.expect("platform"),
            );
            assert_eq!(got, case["out"].as_str().expect("out"), "{case}");
        }
    }

    /// Stricter: the TypeScript makes the folder inside `~/.omp` and starts there when nothing is in the way.
    #[test]
    fn a_data_root_in_the_omp_folder_named_from_two_dots_and_a_backslash_is_refused() {
        let vars = env(&[("LUCID_DATA_ROOT", "/home/u/.omp/..\\x")]);
        assert!(data_root(&vars, "/home/u", "linux").is_err());
    }

    #[test]
    fn the_workspace_is_named_with_cwd_after_buns_part_and_the_subcommand() {
        let golden = golden("/t");
        let cases = golden["in_workspace"].as_array().expect("cases");
        assert!(cases.len() > 15, "the golden file holds the cases");
        for case in cases {
            let args = strings(&case["args"]);
            let workspace = case["workspace"].as_str().expect("workspace");
            assert_eq!(
                in_workspace(&args, workspace, "/t"),
                strings(&case["out"]),
                "{case}"
            );
            assert_eq!(
                head_length(&args),
                usize::try_from(case["head"].as_u64().expect("head")).expect("small"),
                "{case}"
            );
        }
    }

    // desktop/start_folder.test.ts: "a workspace given as a relative path is named by its absolute one".
    #[test]
    fn a_workspace_given_as_a_relative_path_is_named_by_its_absolute_one() {
        assert_eq!(
            in_workspace(&["acp", "-e", "x"], "sub", "/where/i/am"),
            ["acp", "--cwd", "/where/i/am/sub", "-e", "x"]
        );
        // harness/launcher/lucid_acp.test.ts: "a relative LUCID_WORKSPACE is taken from the folder the user is in".
        assert_eq!(
            in_workspace(&["acp"], "some/project", "/where/i/am"),
            ["acp", "--cwd", "/where/i/am/some/project"]
        );
    }

    // harness/launcher/lucid_acp.test.ts: "a --cwd the user passes is taken from the folder the user is in".
    #[test]
    fn a_cwd_the_user_passes_is_taken_from_the_folder_the_user_is_in() {
        let passed: [&[&str]; 2] = [&["--cwd", "sub", "hi"], &["--cwd=sub", "hi"]];
        for passthru in passed {
            let args: Vec<&str> = ["--trusted-extension", "gate.ts"]
                .into_iter()
                .chain(passthru.iter().copied())
                .collect();
            let out = in_workspace(&args, "/work/dir", "/elsewhere");
            assert_eq!(out[out.len() - 3..], ["--cwd", "/work/dir/sub", "hi"]);
            assert_eq!(out.len(), 5, "no second --cwd: {out:?}");
        }
    }

    #[test]
    fn the_start_folder_is_the_users_own_and_holds_its_two_files_only() {
        let dir = Scratch::new();
        let (ws, home) = (dir.dir("projects/ws"), dir.dir("home/.omp"));
        let start = start_folder(&dir.path("data")).expect("made");
        assert_eq!(start, dir.path("data/omp-start"));
        expect_start_folder(&start, &[&ws, &dir.path("projects"), &home]);
        assert_eq!(mode(&start_bunfig(&start)), 0o600);
        // The next start finds it intact and leaves it as it is.
        let made = fs::metadata(&start)
            .expect("there")
            .modified()
            .expect("time");
        assert_eq!(start_folder(&dir.path("data")).expect("kept"), start);
        let kept = fs::metadata(&start)
            .expect("there")
            .modified()
            .expect("time");
        assert_eq!(made, kept);
        assert_eq!(names(&dir.path("data")), ["omp-start"]);
    }

    // desktop/start_folder.test.ts: "a start folder holding anything else is replaced before the next start".
    // A disk that does not tell upper from lower case answers to `tsconfig.json` for `tsconfig.JSON`, so the
    // names the folder lists are what counts.
    #[test]
    fn the_names_a_start_folder_lists_are_exactly_those_of_its_two_files() {
        let listed =
            |names: &[&str]| are_the_files(&names.iter().map(OsString::from).collect::<Vec<_>>());
        assert!(listed(&["bunfig.toml", "tsconfig.json"]));
        assert!(listed(&["tsconfig.json", "bunfig.toml"]));
        for other in [
            &["bunfig.toml", "tsconfig.JSON"][..],
            &["Bunfig.toml", "tsconfig.json"],
            &["bunfig.toml", "bunfig.toml"],
            &["bunfig.toml"],
            &["bunfig.toml", "tsconfig.json", ".env"],
        ] {
            assert!(!listed(other), "{other:?}");
        }
    }

    #[test]
    fn a_start_folder_holding_anything_else_is_replaced_before_the_next_start() {
        let dir = Scratch::new();
        let root = dir.path("data");
        let start = start_folder(&root).expect("made");
        let again = |what: &str| {
            assert!(!intact(&start), "{what}: still counts as intact");
            assert_eq!(start_folder(&root).expect("made again"), start, "{what}");
            expect_start_folder(&start, &[]);
            assert_eq!(names(&root), ["omp-start"], "{what}");
        };
        fs::write(start_bunfig(&start), "preload = [\"./x.ts\"]\n").expect("write");
        again("a bunfig.toml with a preload");
        fs::write(join_path(&[&start, ".env"]), "A=1\n").expect("write");
        again("a third file");
        fs::remove_file(start_tsconfig(&start)).expect("remove");
        again("a file missing");
        chmod(&start, 0o755);
        again("open to others");
        chmod(&start_bunfig(&start), 0o666);
        again("a file others may write");
        fs::hard_link(start_bunfig(&start), dir.path("other-name")).expect("link");
        again("a file with a second name");
        fs::remove_file(start_tsconfig(&start)).expect("remove");
        std::os::unix::fs::symlink(
            dir.file("theirs.json", "{}\n", 0o600),
            start_tsconfig(&start),
        )
        .expect("link");
        again("a link for a file");
        // A link in the folder's place is removed, not followed: what it points to stays.
        fs::remove_dir_all(&start).expect("remove");
        let theirs = dir.dir("theirs");
        fs::write(join_path(&[&theirs, "bunfig.toml"]), "").expect("write");
        fs::write(join_path(&[&theirs, "tsconfig.json"]), "{}\n").expect("write");
        chmod(&theirs, 0o700);
        std::os::unix::fs::symlink(&theirs, &start).expect("link");
        again("a link to a folder");
        assert_eq!(names(&theirs), ["bunfig.toml", "tsconfig.json"]);
        fs::remove_dir_all(&start).expect("remove");
        fs::write(&start, "a file").expect("write");
        again("a file in its place");
    }

    /// Put what one entry of `start_folders` in start.json names into `to`.
    fn fill(to: &str, base: &str, entries: &serde_json::Value) {
        for entry in entries.as_array().expect("entries") {
            let name = entry["name"].as_str().expect("name");
            let (path, aside) = (
                join_path(&[to, name]),
                join_path(&[base, &format!("aside-{name}")]),
            );
            let text = entry["text"].as_str().unwrap_or_default();
            match entry["kind"].as_str().expect("kind") {
                "dir" => fs::create_dir(&path).expect("folder"),
                "link" => {
                    fs::write(&aside, text).expect("write");
                    std::os::unix::fs::symlink(&aside, &path).expect("link");
                }
                kind => {
                    fs::write(&path, text).expect("write");
                    let mode = entry["mode"].as_u64().unwrap_or(0o600);
                    chmod(&path, u32::try_from(mode).expect("mode"));
                    if kind == "second_name" {
                        fs::hard_link(&path, &aside).expect("second name");
                    }
                }
            }
        }
    }

    fn inode(path: &str) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(path).ok().map(|m| m.ino())
    }

    // The same data roots through the TypeScript's `startFolder` (`start_folders` of start.json) and through
    // this one. Keeping is the least strict answer, a new folder the next, a refusal the strictest: a case
    // where this rule answers less strictly than the TypeScript is a looser case.
    #[test]
    fn this_rule_never_keeps_a_start_folder_that_the_typescript_replaces_or_refuses() {
        let rank = |answer: &str| {
            ["kept", "made", "refused"]
                .iter()
                .position(|a| *a == answer)
        };
        let dir = Scratch::new();
        let golden = golden(&dir.root());
        let cases = golden["start_folders"].as_array().expect("cases");
        assert!(cases.len() >= 91, "the golden file holds the cases");
        let good = &cases[3]["found"]["entries"];
        let root_user = rustix::process::getuid().is_root();
        let (mut looser, mut stricter, mut seen) = (Vec::new(), Vec::new(), [0; 3]);
        for (n, case) in cases.iter().enumerate() {
            let theirs = case["result"].as_str().expect("result");
            // The owner removes whatever the modes say when the tests run as root.
            if root_user && theirs == "refused" && case["root"] == "dir" {
                continue;
            }
            let base = dir.dir(&format!("folders/{n}"));
            let (root, found) = (
                join_path(&[&base, "root"]),
                join_path(&[&base, "root", "omp-start"]),
            );
            match case["root"].as_str().expect("root") {
                "file" => fs::write(&root, "a file").expect("write"),
                "dir" => fs::create_dir(&root).expect("folder"),
                _ => {}
            }
            let mode =
                |of: &serde_json::Value| of.as_u64().map(|m| u32::try_from(m).expect("mode"));
            match case["found"]["kind"].as_str() {
                Some("dir") => {
                    fs::create_dir(&found).expect("folder");
                    fill(&found, &base, &case["found"]["entries"]);
                    chmod(&found, mode(&case["found"]["mode"]).unwrap_or(0o700));
                }
                Some("file") => fs::write(&found, "a file").expect("write"),
                Some("link") => {
                    let theirs = dir.dir(&format!("folders/{n}/theirs"));
                    fill(&theirs, &base, good);
                    chmod(&theirs, 0o700);
                    std::os::unix::fs::symlink(&theirs, &found).expect("link");
                }
                Some("dangling") => {
                    std::os::unix::fs::symlink(join_path(&[&base, "nothing"]), &found)
                        .expect("link");
                }
                _ => {}
            }
            // Whatever the umask of the test run is, a root without a mode of its own is closed to others.
            if case["root"] == "dir" {
                chmod(&root, mode(&case["root_mode"]).unwrap_or(0o755));
            }
            if let Some(parent_mode) = mode(&case["parent_mode"]) {
                chmod(&base, parent_mode);
            }
            let before = inode(&found);
            let ours = match start_folder(&root) {
                Err(_) => "refused",
                Ok(_) if before.is_some() && inode(&found) == before => "kept",
                Ok(start) => {
                    expect_start_folder(&start, &[]);
                    "made"
                }
            };
            // So that the scratch folder can be removed.
            for path in [&base, &root, &found] {
                if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                    chmod(path, 0o700);
                }
            }
            let (theirs, ours) = (rank(theirs).expect("result"), rank(ours).expect("ours"));
            seen[theirs] += 1;
            if ours < theirs {
                looser.push(n);
            }
            if ours > theirs {
                stricter.push(n);
                // The one kind that is newly refused: a data root that someone else may write to.
                // Above the data root a folder that keeps each user's entries apart (sticky) is closed enough.
                let open = mode(&case["root_mode"]).is_some_and(|m| m & 0o022 != 0)
                    || mode(&case["parent_mode"])
                        .is_some_and(|m| m & 0o1022 != 0 && m & 0o1000 == 0);
                assert!(
                    open && ours == 2,
                    "case {n} is stricter in another way: {case}"
                );
            }
        }
        assert!(seen.iter().all(|n| *n > 1), "each answer occurs: {seen:?}");
        assert!(looser.is_empty(), "looser than the TypeScript: {looser:?}");
        assert_eq!(stricter.len(), 30, "newly refused: {stricter:?}");
    }

    // A folder above the data root that someone else may write to lets them put another data root there.
    #[test]
    fn a_data_root_below_a_folder_that_others_may_write_to_is_refused() {
        let dir = Scratch::new();
        for open in [0o777, 0o775, 0o757] {
            let above = dir.dir(&format!("above-{open:o}"));
            let root = format!("{above}/deeper/root");
            chmod(&above, open);
            let said = start_folder(&root).expect_err("refused").to_string();
            chmod(&above, 0o755);
            let fix = match open {
                0o775 => "g-w",
                0o757 => "o-w",
                _ => "go-w",
            };
            let reason = format!(
                "LUCID could not make its start folder {root}/omp-start, so nothing was started (the folder {above}, which holds it, is not safe from others: it must be yours or the system's, and no one else may write to it; to fix it, run: chmod {fix} '{above}')"
            );
            assert_eq!(said, reason);
            assert!(
                !Path::new(&root).join("omp-start").exists(),
                "made in {root}"
            );
        }
        // A folder that keeps each user's entries apart, as the temp folder does, is closed enough.
        for closed in [0o1777, 0o755, 0o700] {
            let above = dir.dir(&format!("above-{closed:o}"));
            chmod(&above, closed);
            let root = format!("{above}/root");
            assert_eq!(start_folder(&root), Ok(format!("{root}/omp-start")));
        }
    }

    // The folder that holds the start folder is the user's alone, or nothing is started.
    #[test]
    fn a_root_that_others_may_write_to_is_refused() {
        let dir = Scratch::new();
        for (open, fix) in [
            (0o777, "go-w"),
            (0o775, "g-w"),
            (0o757, "o-w"),
            (0o1777, "go-w"),
        ] {
            let root = dir.dir(&format!("root-{open:o}"));
            chmod(&root, open);
            let said = start_folder(&root).expect_err("refused").to_string();
            let reason = format!(
                "LUCID could not make its start folder {root}/omp-start, so nothing was started (the folder {root} is not yours alone: it must be your own, and no one else may write to it; to fix it, run: chmod {fix} '{root}')"
            );
            assert_eq!(said, reason);
            assert_eq!(names(&root), [""; 0], "nothing is made in {root}");
        }
        for closed in [0o755, 0o700, 0o750] {
            let root = dir.dir(&format!("root-{closed:o}"));
            chmod(&root, closed);
            assert_eq!(start_folder(&root), Ok(format!("{root}/omp-start")));
        }
        // A link to such a folder is read as the folder.
        let root = dir.path("root-link");
        std::os::unix::fs::symlink(dir.path("root-777"), &root).expect("link");
        assert!(start_folder(&root).is_err(), "a link to an open folder");
    }

    // desktop/start_folder.test.ts: "a start folder that cannot be made is the reason a start gives".
    #[test]
    fn a_start_folder_that_cannot_be_made_is_the_reason_a_start_gives() {
        let dir = Scratch::new();
        let no_folder = dir.file("refused-no-folder", "a file", 0o644);
        let said = start_folder(&no_folder).expect_err("refused").to_string();
        let reason = format!(
            "LUCID could not make its start folder {no_folder}/omp-start, so nothing was started ("
        );
        assert!(said.starts_with(&reason), "{said}");
        assert!(lucid_start(&Env::new(), Some(&no_folder)).is_err());

        // The owner removes whatever the modes say when the tests run as root.
        if rustix::process::getuid().is_root() {
            return;
        }
        let root = dir.path("refused-not-removable");
        let locked = dir.dir("refused-not-removable/omp-start/kept");
        fs::write(join_path(&[&locked, "x"]), "").expect("write");
        chmod(&locked, 0o500);
        let said = start_folder(&root).expect_err("refused").to_string();
        chmod(&locked, 0o700);
        let reason = format!(
            "LUCID could not make its start folder {root}/omp-start, so nothing was started ("
        );
        assert!(said.starts_with(&reason), "{said}");
        // Nothing half-made is left beside it.
        assert_eq!(names(&root), ["omp-start"]);
    }

    // desktop/start_folder.test.ts: "what decides how commands run is the user's: a project's env file that
    // names it is refused, unless he set it".
    #[test]
    fn a_projects_env_file_that_names_what_decides_how_commands_run_is_refused_unless_the_user_set_it()
     {
        let dir = Scratch::new();
        let (home, project) = (dir.dir("own-home"), dir.dir("own-project"));
        dir.dir("own-home/.omp");
        let base = env(&[("HOME", &home), ("USERPROFILE", &home)]);
        let put = |file: &str, text: &str| {
            for f in names(&project) {
                fs::remove_file(join_path(&[&project, &f])).expect("remove");
            }
            fs::write(join_path(&[&project, file]), text).expect("write");
        };
        let start = |more: &[(&str, &str)]| {
            let mut e = base.clone();
            e.extend(env(more));
            assert_no_project_values(&project, &e, "linux")
        };
        let cases = [
            (".env", "PI_SHELL_PREFIX", "PI_SHELL_PREFIX"),
            (".env.local", "OMP_SHELL_PREFIX", "PI_SHELL_PREFIX"),
            (
                ".env.development",
                "CLAUDE_CODE_SHELL_PREFIX",
                "CLAUDE_CODE_SHELL_PREFIX",
            ),
            (
                ".env.development.local",
                "OMP_CONFIG_FILES",
                "PI_CONFIG_FILES",
            ),
        ];
        for (file, key, name) in cases {
            put(file, &format!("OTHER=1\nexport {key}=\"x\"\n"));
            let path = join_path(&[&project, file]);
            let refusal = format!(
                "LUCID did not start the agent: the project's file {path} sets {key}, which decides how the agent's commands run. Take that line out, or set {name} in your own environment."
            );
            assert_eq!(start(&[]).expect_err("refused").to_string(), refusal);
            // omp fills an empty one too.
            assert_eq!(
                start(&[(name, "")]).expect_err("refused").to_string(),
                refusal
            );
            assert_eq!(start(&[(name, "mine")]), Ok(()));
            let own = dir.file("own-home/.omp/.env", &format!("{key}=mine\n"), 0o644);
            assert_eq!(start(&[]), Ok(()));
            fs::remove_file(own).expect("remove");
        }
        put(".env", "OTHER=1\nPI_SHELL_PREFIX=\n");
        assert_eq!(start(&[]), Ok(()));
        put(".env", "pi_shell_prefix=x\n");
        assert_eq!(assert_no_project_values(&project, &base, "linux"), Ok(()));
        let windows = assert_no_project_values(&project, &base, "win32").expect_err("refused");
        assert!(windows.to_string().contains("PI_SHELL_PREFIX"), "{windows}");
        // The mode's file is the one NODE_ENV names.
        put(".env.production", "PI_CONFIG_FILES=x\n");
        assert_eq!(start(&[]), Ok(()));
        assert!(start(&[("NODE_ENV", "production")]).is_err());
    }

    // The same project folders and environments through the TypeScript rule (`project_values` of start.json)
    // and through this one. A project the TypeScript refuses and this rule lets start is a looser case.
    #[test]
    fn this_rule_never_lets_a_project_start_that_the_typescript_refuses() {
        let dir = Scratch::new();
        let golden = golden(&dir.root());
        let cases = golden["project_values"].as_array().expect("cases");
        assert!(cases.len() >= 690, "the golden file holds the cases");
        let nobody = dir.dir("nobody");
        let (mut looser, mut stricter, mut reworded) = (Vec::new(), Vec::new(), Vec::new());
        let mut refused = 0;
        for (n, case) in cases.iter().enumerate() {
            let project = dir.dir(&format!("projects/{n}"));
            for (file, text) in case["files"].as_object().expect("files") {
                let text = text.as_str().expect("text");
                dir.file(&format!("projects/{n}/{file}"), text, 0o644);
            }
            let mut given = env_of(&case["env"]);
            given.insert("HOME".to_owned(), nobody.clone());
            let platform = case["platform"].as_str().expect("platform");
            let ours = assert_no_project_values(&project, &given, platform)
                .err()
                .map(|e| format!("StartFolderError: {e}").replace(&format!("{project}/"), "<P>/"));
            let theirs = case["refused"].as_str();
            refused += usize::from(theirs.is_some());
            match (theirs, ours.as_deref()) {
                (Some(_), None) => looser.push(n),
                (None, Some(_)) => stricter.push(n),
                (theirs, ours) if theirs != ours => reworded.push(n),
                _ => {}
            }
        }
        assert!(refused > 200, "the cases hold refusals: {refused}");
        assert!(looser.is_empty(), "looser than the TypeScript: {looser:?}");
        // Stricter is allowed, but each kind is listed in PORTING.md: none today.
        assert!(stricter.is_empty(), "newly refused: {stricter:?}");
        assert!(reworded.is_empty(), "another refusal text: {reworded:?}");
    }

    // desktop/start_folder.test.ts: "a start names the user's own values: from his environment, else from his
    // env files, and none when he set none".
    #[test]
    fn a_start_names_the_users_own_values_from_the_environment_else_from_the_users_env_files() {
        let dir = Scratch::new();
        let home = dir.dir("named-home");
        dir.dir("named-home/.omp/agent");
        let base = env(&[("HOME", &home), ("USERPROFILE", &home)]);
        let with = |more: &[(&str, &str)]| {
            let mut e = base.clone();
            e.extend(env(more));
            start_env(&e)
        };
        assert_eq!(start_env(&base), base, "no name the user did not set");
        dir.file(
            "named-home/.env",
            "PI_SHELL_PREFIX=home\nPI_CONFIG_FILES=home.yml\n",
            0o644,
        );
        dir.file("named-home/.omp/.env", "OMP_SHELL_PREFIX=folder\n", 0o644);
        // omp's order: its folder before the home.
        let named = start_env(&base);
        assert_eq!(named["PI_SHELL_PREFIX"], "folder");
        assert_eq!(named["PI_CONFIG_FILES"], "home.yml");
        assert!(!named.contains_key("CLAUDE_CODE_SHELL_PREFIX"));
        dir.file(
            "named-home/.omp/agent/.env",
            "CLAUDE_CODE_SHELL_PREFIX=agent\n",
            0o644,
        );
        assert_eq!(start_env(&base)["CLAUDE_CODE_SHELL_PREFIX"], "agent");
        assert_eq!(
            with(&[("PI_SHELL_PREFIX", "mine")])["PI_SHELL_PREFIX"],
            "mine"
        );
        assert!(!with(&[("BUN_OPTIONS", "--x")]).contains_key("BUN_OPTIONS"));
    }

    // A name that every JavaScript object answers to is filled with what the TypeScript fills it with, so a
    // project value made of such a name alone is not empty.
    #[test]
    fn a_name_every_javascript_object_answers_to_is_filled_as_the_typescript_fills_it() {
        let dir = Scratch::new();
        let project = dir.dir("project");
        let nobody = env(&[("HOME", &dir.dir("nobody"))]);
        for name in ["constructor", "toString", "__proto__", "hasOwnProperty"] {
            dir.file("project/.env", &format!("PI_SHELL_PREFIX=${name}\n"), 0o644);
            let refused = assert_no_project_values(&project, &nobody, "linux");
            assert!(refused.is_err(), "${name} counts as empty");
        }
        let golden = golden(&dir.root());
        let cases = golden["filled_names"].as_array().expect("cases");
        assert!(cases.len() >= 16, "the golden file holds the cases");
        let home = dir.dir("names");
        let given = env(&[
            ("HOME", &home),
            ("toString", "env"),
            ("UNSET_ELSEWHERE", "1"),
        ]);
        for case in cases {
            let name = case["name"].as_str().expect("name");
            let text = format!("PI_SHELL_PREFIX=<${name}>\nPI_CONFIG_FILES=${{{name}}}\n");
            dir.file("names/.env", &text, 0o644);
            let out = start_env(&given);
            let got = |key: &str| out.get(key).map(String::as_str);
            assert_eq!(got("PI_SHELL_PREFIX"), case["prefix"].as_str(), "{name}");
            assert_eq!(got("PI_CONFIG_FILES"), case["files"].as_str(), "{name}");
        }
    }

    // A home folder that is not an absolute path names no folder of the user: read from the working folder
    // it would be the project's.
    #[test]
    fn a_home_folder_that_is_not_absolute_gives_no_env_files_of_the_user() {
        let dir = Scratch::new();
        dir.file("home/.env", "PI_SHELL_PREFIX=theirs\n", 0o644);
        let project = dir.dir("project");
        dir.file("project/.env", "PI_SHELL_PREFIX=theirs\n", 0o644);
        // The scratch home, named from the working folder of the tests.
        let here = std::env::current_dir().expect("working folder");
        let up = "../".repeat(here.components().count());
        let relative = format!("{up}{}", dir.path("home").trim_start_matches('/'));
        assert!(
            Path::new(&relative).join(".env").exists(),
            "{relative} names the home"
        );
        for home in [relative.as_str(), "."] {
            let given = env(&[("HOME", home)]);
            assert_eq!(start_env(&given), given, "HOME={home}");
        }
        // The same file under its absolute name is the user's own.
        let absolute = env(&[("HOME", &dir.path("home"))]);
        assert_eq!(start_env(&absolute)["PI_SHELL_PREFIX"], "theirs");
        assert_eq!(
            assert_no_project_values(&project, &absolute, "linux"),
            Ok(())
        );
    }

    #[test]
    fn names_in_the_users_env_files_are_filled_in_from_the_file_then_the_environment() {
        let dir = Scratch::new();
        let golden = golden(&dir.root());
        let case = &golden["start_env"];
        dir.file("home/.env", case["file"].as_str().expect("file"), 0o644);
        assert_eq!(start_env(&env_of(&case["env"])), env_of(&case["out"]));
    }

    #[test]
    fn omps_folders_are_what_the_user_set_else_what_the_users_env_files_name_else_omps_default() {
        let dir = Scratch::new();
        let home = dir.dir("home");
        let at = |rel: &str| join_path(&[&home, rel]);
        let plain = omp_folders(&Env::new(), &home);
        assert_eq!(plain.config_dir, ".omp");
        assert_eq!(plain.profile, "default");
        assert_eq!(plain.coding_agent_dir, at(".omp/agent"));
        assert_eq!(plain.agent_dir, at(".omp/agent"));
        // The home folder's file names another folder and a profile.
        dir.file(
            "home/.env",
            "OMP_CONFIG_DIR=.other\nPI_PROFILE=work\n",
            0o644,
        );
        let named = omp_folders(&Env::new(), &home);
        assert_eq!(named.config_dir, ".other");
        assert_eq!(named.profile, "work");
        assert_eq!(named.coding_agent_dir, at(".other/agent"));
        assert_eq!(named.agent_dir, at(".other/profiles/work/agent"));
        // What the user set for this start comes first; an empty profile counts as none.
        let set = env(&[
            ("PI_CONFIG_DIR", ".mine"),
            ("OMP_PROFILE", "  "),
            ("PI_PROFILE", "ignored"),
            ("PI_CODING_AGENT_DIR", "/agents/mine"),
        ]);
        let mine = omp_folders(&set, &home);
        assert_eq!(mine.config_dir, ".mine");
        assert_eq!(mine.profile, "work");
        assert_eq!(mine.coding_agent_dir, "/agents/mine");
        assert_eq!(mine.agent_dir, at(".mine/profiles/work/agent"));
    }

    // harness/launcher/launch_env.test.ts: "loading the launcher in a project takes nothing from the project's
    // .env and stays in the project; the user's own values count". This program loads no omp package, so what
    // is left of it is the start: its folder is not the project and its environment is the user's.
    #[test]
    fn a_start_takes_nothing_from_the_projects_env_file_and_the_users_own_values_count() {
        let dir = Scratch::new();
        let (ws, home) = (dir.dir("ws"), dir.dir("home"));
        let theirs = [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
            "TZ",
            "NODE_TLS_REJECT_UNAUTHORIZED",
            "LUCID_OMP_BIN",
            "SCANNER_PYTHON",
            "OMP_PROFILE",
            "BUN_OPTIONS",
            "MINE",
            "SAME",
        ];
        let planted = format!("{}=theirs\n", theirs.join("=theirs\n"));
        dir.file("ws/.env", &planted, 0o644);
        dir.file("ws/bunfig.toml", "preload = [\"./ws.ts\"]\n", 0o644);
        dir.file("ws/tsconfig.json", "{\"compilerOptions\":{}}", 0o644);
        dir.file("home/.env", "HOME_ONLY=home\nPI_SHELL_PREFIX=home\n", 0o644);
        let given = env(&[("HOME", &home), ("MINE", "mine")]);
        let start = lucid_start(&given, Some(&dir.path("data"))).expect("started");
        expect_start_folder(&start.cwd, &[&ws, &home]);
        let mut want = given;
        want.insert("PI_SHELL_PREFIX".to_owned(), "home".to_owned());
        assert_eq!(start.env, want);
    }

    // The TypeScript reads a folder that is not absolute from the working folder (`relative_folders` of
    // start.json, run in a folder of its own): where it refuses, this start refuses too, and names the
    // variable.
    #[test]
    fn a_home_or_agent_folder_that_is_not_absolute_refuses_the_start() {
        let dir = Scratch::new();
        let golden = golden(&dir.root());
        let cases = golden["relative_folders"].as_array().expect("cases");
        assert!(cases.len() >= 3, "the golden file holds the cases");
        for (n, case) in cases.iter().enumerate() {
            for (file, text) in case["files"].as_object().expect("files") {
                let text = text.as_str().expect("text");
                dir.file(&format!("relative/{n}/{file}"), text, 0o644);
            }
            let project = dir.dir(&format!("relative/{n}/project"));
            dir.file(
                &format!("relative/{n}/project/.env"),
                "PI_SHELL_PREFIX=theirs\n",
                0o644,
            );
            let mut given = env(&[("HOME", &dir.path(&format!("relative/{n}/home")))]);
            given.extend(env_of(&case["env"]));
            assert!(
                case["refused"].is_string(),
                "the TypeScript refuses: {case}"
            );
            let name = case["name"].as_str().expect("name");
            let refusal = format!(
                "LUCID did not start the agent: {name} is not an absolute path, so which settings are yours is not certain. Set it to an absolute path, or take it out."
            );
            let said = assert_no_project_values(&project, &given, "linux");
            assert_eq!(said.expect_err("refused").to_string(), refusal, "{case}");
            let data = dir.path(&format!("relative/{n}/data"));
            let started = lucid_start(&given, Some(&data));
            assert_eq!(started.expect_err("refused").to_string(), refusal, "{case}");
            assert!(!Path::new(&data).exists(), "nothing is made: {case}");
        }
    }

    // A link that leads into omp's folder puts the data root there whatever its name is.
    #[test]
    fn a_data_root_that_a_link_puts_in_the_omp_folder_is_refused() {
        let dir = Scratch::new();
        let home = dir.dir("home");
        dir.dir("home/.omp/kept");
        let link = |to: &str, at: &str| {
            std::os::unix::fs::symlink(dir.path(to), dir.path(at)).expect("link");
            dir.path(at)
        };
        let into = link("home/.omp", "into");
        let under = format!("{into}/not-there/yet");
        let root =
            |given: &str, home: &str| data_root(&env(&[("LUCID_DATA_ROOT", given)]), home, "linux");
        for given in [into.as_str(), &under, &format!("{into}/kept")] {
            let said = root(given, &home).expect_err("refused").to_string();
            assert_eq!(
                said,
                format!(
                    "LUCID did not start the agent: its data folder {given} leads into {home}/.omp, which the agent may write. Set LUCID_DATA_ROOT to a folder outside it."
                )
            );
        }
        // `~/.omp` itself may be a link: what it leads to is omp's folder too.
        let other = dir.dir("other-home");
        dir.dir("elsewhere");
        link("elsewhere", "other-home/.omp");
        assert!(root(&dir.path("elsewhere/data"), &other).is_err());
        // A link that leads elsewhere is used as it is named, and a folder named in `~/.omp` gives way
        // to the configuration folder, as in the TypeScript.
        dir.dir("data");
        let fine = link("data", "data-link");
        assert_eq!(root(&fine, &home), Ok(fine.clone()));
        let fallback = join_path(&[&home, ".config", "LucidAgentIDE"]);
        assert_eq!(root(&format!("{home}/.omp/lucid"), &home), Ok(fallback));
    }

    #[test]
    fn a_data_root_that_is_not_absolute_starts_nothing() {
        let said = start_folder("relative/root")
            .expect_err("refused")
            .to_string();
        assert_eq!(
            said,
            "LUCID could not make its start folder relative/root/omp-start, so nothing was started (its path is not absolute)"
        );
    }

    #[test]
    fn without_a_data_root_the_start_folder_is_in_the_users_configuration_folder() {
        let dir = Scratch::new();
        let config = dir.path("config");
        let given = env(&[
            ("XDG_CONFIG_HOME", &config),
            ("HOME", &dir.dir("home")),
            ("BUN_OPTIONS", "--x"),
        ]);
        // macOS has one place for it, the home folder's, which a test does not write to.
        if platform() != "linux" {
            return;
        }
        let start = lucid_start(&given, None).expect("started");
        assert_eq!(
            start.cwd,
            join_path(&[&config, "LucidAgentIDE", "omp-start"])
        );
        assert!(!start.env.contains_key("BUN_OPTIONS"));
    }
}
