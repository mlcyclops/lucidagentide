// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How LUCID's own code names a program it starts (port of `desktop/exe_path.ts`, ADR-0833).
//!
//! A first-party spawn never passes a bare name: a Windows system tool by its System32 path, anything
//! else from PATH's absolute entries only. When none resolves the caller gets an error, never the bare
//! name back (fail-closed). TS defaults (`process.env`, `process.platform`, `isExecutable`) are explicit
//! parameters here.

use std::collections::HashMap;
use std::fmt;
use std::hash::BuildHasher;

use crate::jsnode::{js_trim, posix, win32};

/// The bits of the environment PATH lookup needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathEnv {
    /// TS `process.platform` value.
    pub platform: String,
    /// PATH value ("" when unset).
    pub path: String,
    /// PATHEXT value, when set.
    pub path_ext: Option<String>,
}

/// Error of [`require_program`], [`absolute_program`] and [`system_tool`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramNotFound {
    /// The program name that did not resolve.
    pub bin: String,
}

impl fmt::Display for ProgramNotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bin = &self.bin;
        write!(
            f,
            "{bin} is not installed (LUCID looked in the folders on PATH; it never runs a {bin} from the working folder)"
        )
    }
}

impl std::error::Error for ProgramNotFound {}

/// Is `p` a file this platform can execute? Any error is false.
pub fn is_executable(p: &str, platform: &str) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    if platform == "win32" {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Case-insensitive lookup of an environment variable (Windows spells it Path, POSIX PATH).
/// Quirk: two keys differing only in case pick an unspecified one (TS: the first inserted).
pub fn env_value<'a, S: BuildHasher>(
    env: &'a HashMap<String, String, S>,
    name: &str,
) -> Option<&'a str> {
    let lower = name.to_lowercase();
    env.iter()
        .find(|(k, _)| k.to_lowercase() == lower)
        .map(|(_, v)| v.as_str())
}

/// [`PathEnv`] from an environment map (TS `pathEnvFrom`).
pub fn path_env_from<S: BuildHasher>(env: &HashMap<String, String, S>, platform: &str) -> PathEnv {
    PathEnv {
        platform: platform.to_string(),
        path: env_value(env, "PATH").unwrap_or("").to_string(),
        path_ext: env_value(env, "PATHEXT").map(str::to_string),
    }
}

/// `^"(.*)"$`: one pair of surrounding quotes, when the inside has no line terminator.
fn strip_quotes(d: &str) -> &str {
    match d.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        Some(inner) if !inner.contains(['\n', '\r', '\u{2028}', '\u{2029}']) => inner,
        _ => d,
    }
}

/// The first executable named `bin` on PATH. On Windows only PATHEXT extensions count. Relative PATH
/// entries are skipped, so a file an agent wrote into its working folder cannot stand in for the real CLI.
pub fn find_on_path(
    bin: &str,
    env: &PathEnv,
    mut is_exec: impl FnMut(&str, &str) -> bool,
) -> Option<String> {
    // A name with a folder in it is a relative path, not a PATH lookup.
    if bin.is_empty() || bin.contains(['/', '\\']) {
        return None;
    }
    let win = env.platform == "win32";
    let dirs: Vec<&str> = env
        .path
        .split(if win { ';' } else { ':' })
        .map(|d| strip_quotes(js_trim(d)))
        .filter(|d| !d.is_empty() && is_fully_qualified(d, &env.platform))
        .collect();
    let exts: Vec<String> = if win {
        env.path_ext
            .as_deref()
            .filter(|e| !e.is_empty())
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .map(|e| js_trim(e).to_lowercase())
            .filter(|e| e.starts_with('.'))
            .collect()
    } else {
        vec![String::new()]
    };
    // A name that already carries a runnable extension (`blender.exe`) is looked up as given.
    let names: Vec<String> = if win && exts.contains(&win32::extname(bin).to_lowercase()) {
        vec![bin.to_string()]
    } else {
        exts.iter().map(|e| format!("{bin}{e}")).collect()
    };
    for dir in dirs {
        for name in &names {
            let p = if win {
                win32::join(&[dir, name])
            } else {
                posix::join(&[dir, name])
            };
            if is_exec(&p, &env.platform) {
                return Some(p);
            }
        }
    }
    None
}

/// Is `p` an absolute path that names one place whatever the working folder is? Windows: a drive and a
/// root (`C:\`) or a UNC/device path (`\\server\share`); a drive-less `\tools` and `C:tools` are not.
pub fn is_fully_qualified(p: &str, platform: &str) -> bool {
    if platform != "win32" {
        return p.starts_with('/');
    }
    let c: Vec<char> = p.chars().take(3).collect();
    let sep = |x: char| x == '\\' || x == '/';
    match c.as_slice() {
        [a, ':', s, ..] if a.is_ascii_alphabetic() && sep(*s) => true,
        [a, b, c3, ..] => sep(*a) && sep(*b) && !sep(*c3),
        _ => false,
    }
}

/// The Windows command interpreter as an absolute path: `ComSpec` when it names a cmd.exe by absolute
/// path, else `<SystemRoot>\System32\cmd.exe`, else None. Never a bare "cmd.exe".
pub fn system_shell(comspec: Option<&str>, system_root: Option<&str>) -> Option<String> {
    if let Some(c) = comspec.filter(|c| !c.is_empty())
        && is_fully_qualified(c, "win32")
        && win32::basename(c).to_lowercase() == "cmd.exe"
    {
        return Some(c.to_string());
    }
    let root = system_root.filter(|r| !r.is_empty() && is_fully_qualified(r, "win32"))?;
    Some(win32::join(&[root, "System32", "cmd.exe"]))
}

/// A Windows system tool by its absolute System32 path: `SystemRoot` when absolute, else `C:\Windows`.
pub fn system32_exe<S: BuildHasher>(name: &str, env: &HashMap<String, String, S>) -> String {
    let root =
        env_value(env, "SystemRoot").filter(|r| !r.is_empty() && is_fully_qualified(r, "win32"));
    win32::join(&[root.unwrap_or("C:\\Windows"), "System32", name])
}

/// Windows PowerShell 5.1 by its absolute path.
pub fn powershell_exe<S: BuildHasher>(env: &HashMap<String, String, S>) -> String {
    system32_exe(
        &win32::join(&["WindowsPowerShell", "v1.0", "powershell.exe"]),
        env,
    )
}

/// A program named on PATH as an absolute path from PATH's absolute entries, or None.
pub fn program_path<S: BuildHasher>(
    bin: &str,
    env: &HashMap<String, String, S>,
    platform: &str,
    is_exec: impl FnMut(&str, &str) -> bool,
) -> Option<String> {
    find_on_path(bin, &path_env_from(env, platform), is_exec)
}

/// An `argv[0]` a caller passes through: kept when already fully qualified, else resolved like
/// [`require_program`].
///
/// # Errors
/// [`ProgramNotFound`] when `cmd` is not fully qualified and is not on PATH.
pub fn absolute_program<S: BuildHasher>(
    cmd: &str,
    env: &HashMap<String, String, S>,
    platform: &str,
    is_exec: impl FnMut(&str, &str) -> bool,
) -> Result<String, ProgramNotFound> {
    if is_fully_qualified(cmd, platform) {
        return Ok(cmd.to_string());
    }
    require_program(cmd, env, platform, is_exec)
}

/// A tool both platforms ship (tar): Windows' own System32 copy, else the absolute PATH entry.
///
/// # Errors
/// [`ProgramNotFound`] when not on win32 and `name` is not on PATH.
pub fn system_tool<S: BuildHasher>(
    name: &str,
    env: &HashMap<String, String, S>,
    platform: &str,
    is_exec: impl FnMut(&str, &str) -> bool,
) -> Result<String, ProgramNotFound> {
    if platform == "win32" {
        return Ok(system32_exe(&format!("{name}.exe"), env));
    }
    require_program(name, env, platform, is_exec)
}

/// [`program_path`], failing closed: the absolute path, or an error naming the missing program.
///
/// # Errors
/// [`ProgramNotFound`] when `bin` is not on PATH's absolute entries.
pub fn require_program<S: BuildHasher>(
    bin: &str,
    env: &HashMap<String, String, S>,
    platform: &str,
    is_exec: impl FnMut(&str, &str) -> bool,
) -> Result<String, ProgramNotFound> {
    program_path(bin, env, platform, is_exec).ok_or_else(|| ProgramNotFound {
        bin: bin.to_string(),
    })
}
