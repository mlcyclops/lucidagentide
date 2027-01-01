// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Directory lister for the in-app folder browser, with injectable filesystem and path flavour.

use std::cmp::Ordering;

/// Sentinel `path` meaning "the computer level": list drives (Windows only).
pub const COMPUTER: &str = "computer:";

#[derive(Debug, Clone, PartialEq, Eq)]
/// One folder in a listing.
pub struct FsEntry {
    /// Display name.
    pub name: String,
    /// Full path.
    pub path: String,
    /// Whether it holds a `.git` entry.
    pub is_git: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Result of [`list_dir`].
pub struct FsListing {
    /// The directory listed, or `COMPUTER` at the Windows drive level.
    pub path: String,
    /// Where "up" goes, or `None` at the top.
    pub parent: Option<String>,
    /// The home directory.
    pub home: String,
    /// Whether it holds a `.git` entry.
    pub is_git: bool,
    /// Child folders, sorted by name.
    pub dirs: Vec<FsEntry>,
}

/// Path semantics to use, whatever the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum Platform {
    /// POSIX paths.
    Posix,
    /// Windows paths.
    Win32,
}

/// Injected environment; every `None` falls back to the real host.
#[derive(Default)]
pub struct FsDeps<'a> {
    /// Path flavour.
    pub platform: Option<Platform>,
    /// Home directory.
    pub home: Option<String>,
    /// Whether a path exists.
    pub exists: Option<&'a dyn Fn(&str) -> bool>,
    /// Whether a path is a directory.
    pub is_dir: Option<&'a dyn Fn(&str) -> bool>,
    /// Lists a directory.
    pub readdir: Option<&'a ReaddirFn<'a>>,
    /// Lists drive roots (Windows).
    pub drives: Option<&'a dyn Fn() -> Vec<String>>,
    /// Managed roots; `None` or empty means the whole filesystem.
    pub allowed_roots: Option<Vec<String>>,
}

impl std::fmt::Debug for FsDeps<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FsDeps")
            .field("platform", &self.platform)
            .field("home", &self.home)
            .field("allowed_roots", &self.allowed_roots)
            .finish_non_exhaustive()
    }
}

/// Injected directory reader: child names of a path.
pub type ReaddirFn<'a> = dyn Fn(&str) -> Vec<String> + 'a;

/// Minimal Node `path.posix` / `path.win32`.
#[derive(Clone, Copy)]
enum Pm {
    Posix,
    Win32,
}

impl Pm {
    fn sep(self) -> &'static str {
        match self {
            Pm::Posix => "/",
            Pm::Win32 => "\\",
        }
    }

    fn is_sep(self, c: char) -> bool {
        c == '/' || (matches!(self, Pm::Win32) && c == '\\')
    }

    /// `(device, absolute, rest)`; the device is `C:` or `\\server\share` on win32.
    fn split_root(self, p: &str) -> (String, bool, &str) {
        if matches!(self, Pm::Posix) {
            return (String::new(), p.starts_with('/'), p);
        }
        let seps = |s: &str| s.chars().take_while(|&c| self.is_sep(c)).count();
        if seps(p) >= 2 {
            let after = &p[2..];
            let server_len = after.find(|c| self.is_sep(c)).unwrap_or(after.len());
            let (server, tail) = after.split_at(server_len);
            let tail = &tail[seps(tail)..];
            let share_len = tail.find(|c| self.is_sep(c)).unwrap_or(tail.len());
            if !server.is_empty() && share_len > 0 {
                let (share, rest) = tail.split_at(share_len);
                return (format!("\\\\{server}\\{share}"), true, rest);
            }
        }
        let b = p.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            let abs = p[2..].chars().next().is_some_and(|c| self.is_sep(c));
            return (p[..2].to_string(), abs, &p[2..]);
        }
        (String::new(), p.starts_with(|c| self.is_sep(c)), p)
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "private helper mirroring Node path internals"
    )]
    fn parts(self, rest: &str, abs: bool, collapse: bool) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for s in rest.split(|c| self.is_sep(c)).filter(|s| !s.is_empty()) {
            if !collapse {
                out.push(s);
            } else if s == "." {
            } else if s == ".." {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !abs {
                    out.push("..");
                }
            } else {
                out.push(s);
            }
        }
        out
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "private helper mirroring Node path internals"
    )]
    fn build(self, device: &str, abs: bool, parts: &[&str]) -> String {
        let root = if abs { self.sep() } else { "" };
        format!("{device}{root}{}", parts.join(self.sep()))
    }

    fn cwd() -> String {
        std::env::current_dir()
            .map_or_else(|_| "/".to_string(), |p| p.to_string_lossy().into_owned())
    }

    fn resolve(self, p: &str) -> String {
        let (mut device, mut abs, mut rest) = self.split_root(p);
        let joined;
        if !abs && matches!(self, Pm::Win32) && !device.is_empty() {
            // ponytail: drive-relative "C:foo" is treated as "C:\foo"; Node consults per-drive cwd env.
            abs = true;
        } else if !abs {
            joined = format!("{}{}{p}", Self::cwd(), self.sep());
            let (d, a, r) = self.split_root(&joined);
            // Re-split on the owned string; the root of the cwd decides the device.
            device = d;
            abs = a;
            let parts = self.parts(r, abs, true);
            return self.build(&device, abs, &parts);
        } else if matches!(self, Pm::Win32) && device.is_empty() {
            // `\folder` lies on the drive of the current folder.
            device = self.split_root(&Self::cwd()).0;
        }
        if !abs {
            rest = p;
        }
        let parts = self.parts(rest, abs, true);
        self.build(&device, abs, &parts)
    }

    fn normalize(self, p: &str) -> String {
        if p.is_empty() {
            return ".".to_string();
        }
        let (device, abs, rest) = self.split_root(p);
        let parts = self.parts(rest, abs, true);
        let mut out = self.build(&device, abs, &parts);
        if out.is_empty() {
            out.push('.');
        }
        if p.ends_with(|c| self.is_sep(c)) && !parts.is_empty() {
            out.push_str(self.sep());
        }
        out
    }

    fn join(self, a: &str, b: &str) -> String {
        match (a.is_empty(), b.is_empty()) {
            (true, true) => ".".to_string(),
            (true, false) => self.normalize(b),
            (false, true) => self.normalize(a),
            _ => self.normalize(&format!("{a}{}{b}", self.sep())),
        }
    }

    fn dirname(self, p: &str) -> String {
        let (device, abs, rest) = self.split_root(p);
        let mut parts = self.parts(rest, abs, false);
        if parts.pop().is_none() {
            return if device.is_empty() && !abs {
                ".".to_string()
            } else {
                self.build(&device, abs, &[])
            };
        }
        if parts.is_empty() && device.is_empty() && !abs {
            return ".".to_string();
        }
        self.build(&device, abs, &parts)
    }
}

/// `localeCompare` stand-in: case-insensitive, lowercase first on ties. Not ICU (see PORTING.md).
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| {
        for (x, y) in a.chars().zip(b.chars()) {
            if x != y {
                return match (x.is_lowercase(), y.is_lowercase()) {
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    _ => x.cmp(&y),
                };
            }
        }
        a.len().cmp(&b.len())
    })
}

fn is_windows_drive_root(p: &str) -> bool {
    let b = p.as_bytes();
    match b.len() {
        2 => b[0].is_ascii_alphabetic() && b[1] == b':',
        3 => b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\'),
        _ => false,
    }
}

/// `cand` is `root` or below it; `root + sep` prefix, so `/home/user-evil` is outside `/home/user`.
fn within(pm: Pm, root: &str, cand: &str) -> bool {
    let (r, c) = (pm.resolve(root), pm.resolve(cand));
    c == r || c.starts_with(&format!("{r}{}", pm.sep()))
}

fn host_exists(p: &str) -> bool {
    std::path::Path::new(p).exists()
}

fn host_is_dir(p: &str) -> bool {
    std::path::Path::new(p).is_dir()
}

fn host_readdir(p: &str) -> Vec<String> {
    std::fs::read_dir(p)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn host_drives() -> Vec<String> {
    (b'C'..=b'Z')
        .map(|c| format!("{}:\\", char::from(c)))
        .filter(|r| host_exists(r))
        .collect()
}

/// `os.homedir()`: on Windows USERPROFILE wins over HOME (Git Bash and MSYS2 set HOME).
fn host_home() -> String {
    std::env::home_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// List `want` for the folder browser. `None` or empty starts at home (or the first allowed root).
pub fn list_dir(want: Option<&str>, deps: &FsDeps<'_>) -> FsListing {
    let platform = deps.platform.unwrap_or(if cfg!(windows) {
        Platform::Win32
    } else {
        Platform::Posix
    });
    let pm = if platform == Platform::Win32 {
        Pm::Win32
    } else {
        Pm::Posix
    };
    let home = deps.home.clone().unwrap_or_else(host_home);
    let exists = deps.exists.unwrap_or(&host_exists);
    let is_dir = deps.is_dir.unwrap_or(&host_is_dir);
    let readdir = deps.readdir.unwrap_or(&host_readdir);
    let drives = deps.drives.unwrap_or(&host_drives);
    let roots: Option<Vec<String>> = deps
        .allowed_roots
        .as_ref()
        .filter(|r| !r.is_empty())
        .map(|r| r.iter().map(|x| pm.resolve(x)).collect());

    if platform == Platform::Win32 && want == Some(COMPUTER) {
        let list = roots.unwrap_or_else(drives);
        let mut dirs: Vec<FsEntry> = list
            .into_iter()
            .filter(|d| exists(d) && is_dir(d))
            .map(|d| {
                let trimmed = d.trim_end_matches(['/', '\\']);
                let name = if trimmed.is_empty() {
                    d.clone()
                } else {
                    trimmed.to_string()
                };
                let is_git = exists(&pm.join(&d, ".git"));
                FsEntry {
                    name,
                    path: d,
                    is_git,
                }
            })
            .collect();
        dirs.sort_by(|a, b| locale_cmp(&a.name, &b.name));
        return FsListing {
            path: COMPUTER.to_string(),
            parent: None,
            home,
            is_git: false,
            dirs,
        };
    }

    let first_root = match &roots {
        Some(r) => pm.resolve(&r[0]),
        None => pm.resolve(&home),
    };
    let mut base = match want.filter(|w| !w.is_empty()) {
        Some(w) => pm.resolve(w),
        None => first_root.clone(),
    };
    if let Some(r) = &roots
        && !r.iter().any(|root| within(pm, root, &base))
    {
        base.clone_from(&first_root);
    }
    if !exists(&base) || !is_dir(&base) {
        base = first_root;
    }

    let mut dirs: Vec<FsEntry> = readdir(&base)
        .into_iter()
        .filter(|n| !n.starts_with('.'))
        .filter_map(|name| {
            let full = pm.join(&base, &name);
            is_dir(&full).then(|| {
                let is_git = exists(&pm.join(&full, ".git"));
                FsEntry {
                    name,
                    path: full,
                    is_git,
                }
            })
        })
        .collect();
    dirs.sort_by(|a, b| locale_cmp(&a.name, &b.name));

    let parent = parent_of(pm, platform, &base, roots.as_deref());
    let is_git = exists(&pm.join(&base, ".git"));
    FsListing {
        path: base,
        parent,
        home,
        is_git,
        dirs,
    }
}

/// The "up" target, clamped to the top; the `COMPUTER` sentinel above a Windows drive root.
fn parent_of(pm: Pm, platform: Platform, base: &str, roots: Option<&[String]>) -> Option<String> {
    if let Some(roots) = roots {
        if roots.iter().any(|r| pm.resolve(r) == base) {
            return None;
        }
        let up = pm.dirname(base);
        return (up != base && roots.iter().any(|r| within(pm, r, &up))).then_some(up);
    }
    if platform == Platform::Win32 && is_windows_drive_root(base) {
        return Some(COMPUTER.to_string());
    }
    let up = pm.dirname(base);
    (up != base).then_some(up)
}
