// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where a sandbox program is, and whether it can be trusted to be started.
//!
//! The TypeScript starts the first program of the name on PATH (`Bun.which`). This finds every one that could be
//! meant, takes the first that the current user cannot change, and says which other one it passed over, so that
//! a sandbox which does not start is never answered with a passthrough while another program might have worked.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use lucid_base::exe_path::program_path;
use lucid_policy::managed_config::WhoCanChange;

use super::folders::real_or;
use super::seatbelt;
use super::win_paths::{below, key};
use crate::repo::Env;

/// Where a lookup found a program.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Located {
    /// The program to start.
    At {
        /// Its absolute path, where the current user cannot change it.
        path: String,
        /// Another program of the name on PATH that could have been started instead and is not: the sandbox may
        /// work with that one.
        passed_over: Option<String>,
    },
    /// Only at this path, which is not trusted: a relative folder of PATH, a name that is not text, or a file or
    /// folder that somebody other than the administrator could change.
    Untrusted(String),
    /// Nowhere.
    Missing,
}

/// The name of the program the bwrap probe runs inside the sandbox. bubblewrap looks it up there again and goes
/// on past one it cannot start, so any other one on PATH counts as passed over, not only an earlier one.
pub(super) const INNER: &str = "true";

/// Where the program `bin` of a sandbox is on this machine, for the PATH `path` as the system holds it.
///
/// On Linux and macOS an entry of PATH counts when this user can start the file there, an empty entry being the
/// working folder, and nothing is normalised. The first one that can be trusted is the answer: it is in an
/// absolute folder, and neither that folder, the file nor the file's folder (real paths) can be written by the
/// current user, a group or others. For root they must belong to root, be closed to group and others, and lie
/// outside the home folder `home` and the workspace `workspace`, which are writable inside the sandbox. When one
/// of the two is not an absolute path, nothing is trusted. The
/// answer names the folder by its real path, so no link on the way to it can be pointed elsewhere.
///
/// `sandbox-exec` is started only where macOS has it.
pub fn locate_program(
    bin: &str,
    path: &OsStr,
    home: &str,
    workspace: &str,
    platform: &str,
) -> Located {
    if platform == "win32" {
        return on_windows(bin, path);
    }
    if bin == seatbelt::PROGRAM {
        return system_program(seatbelt::SYSTEM_PATH, bin, path);
    }
    let asker = Asker {
        euid: euid(),
        writable: [home, workspace],
        owner_and_mode: &owner_and_mode,
    };
    search(bin, path, &asker)
}

/// The helper of Windows, from the absolute entries of PATH. A PATH that is not text and names no helper in its
/// readable entries may name one in another.
fn on_windows(bin: &str, path: &OsStr) -> Located {
    let mut env = Env::from([("PATH".to_owned(), path.to_string_lossy().into_owned())]);
    if let Some(ext) = std::env::var_os("PATHEXT") {
        env.insert("PATHEXT".to_owned(), ext.to_string_lossy().into_owned());
    }
    match program_path(bin, &env, "win32", lucid_base::exe_path::is_executable) {
        Some(found) => Located::At {
            path: found,
            passed_over: None,
        },
        None if path.to_str().is_none() => Located::Untrusted(path.to_string_lossy().into_owned()),
        None => Located::Missing,
    }
}

/// Why the file or folder at the real path `path`, which runs outside every sandbox on Windows or decides what does, is
/// not trusted, or `None` when it is.
///
/// - It must not lie in a folder of `writable`, the real paths of what a session may write.
/// - It must belong to the owner of this program (`own`), SYSTEM, the administrators or `TrustedInstaller`: an owner can
///   always change the rights.
/// - Nobody a session can act as may change it. A container acts as its own accounts (`S-1-15-..`), and what an
///   earlier session was given stays on the disk. Everyone, Anonymous, Guests and Users may not either, nor an account
///   that cannot be read.
///
/// The user may change it: an installation for one user is that user's, and `lucid.exe` lies beside it with the same
/// rights, so a stricter rule for the helper would protect nothing.
pub(super) fn distrust(
    path: &str,
    facts: Result<WhoCanChange, String>,
    own: &str,
    writable: &[String],
) -> Option<String> {
    const NOBODY: [&str; 5] = ["", "S-1-1-0", "S-1-5-7", "S-1-5-32-545", "S-1-5-32-546"];
    if let Some(folder) = writable
        .iter()
        .find(|w| below(path, w) || key(path) == key(w))
    {
        return Some(format!(
            "{path} lies in {folder}, which the session may write"
        ));
    }
    let who = match facts {
        Ok(who) => who,
        Err(e) => return Some(format!("it is not known who may change {path} ({e})")),
    };
    if !who.owner_is_system && (own.is_empty() || who.owner != own) {
        return Some(format!(
            "{path} belongs to {}, not to the owner of this program",
            who.owner
        ));
    }
    let Some(others) = who.others else {
        return Some(format!("everybody can change {path}"));
    };
    let other = others
        .iter()
        .find(|sid| NOBODY.contains(&sid.as_str()) || sid.starts_with("S-1-15-"))?;
    let other = if other.is_empty() {
        "an unknown account"
    } else {
        other
    };
    Some(format!("{other} can change {path}"))
}

/// The program of macOS at `system`. Another one that comes first on PATH is what the TypeScript starts.
pub(super) fn system_program(system: &str, bin: &str, path: &OsStr) -> Located {
    let first = candidates(bin, path).next().map(|(_, file)| file);
    if startable(Path::new(system)) {
        let real = std::fs::canonicalize(system).ok();
        return Located::At {
            path: system.to_owned(),
            passed_over: first
                .filter(|file| std::fs::canonicalize(file).ok() != real)
                .map(|file| shown(&file)),
        };
    }
    first.map_or(Located::Missing, |file| Located::Untrusted(shown(&file)))
}

/// Who asks: the user, the folders the sandbox leaves writable, and how a file's owner and mode are read.
pub(super) struct Asker<'a> {
    pub(super) euid: u32,
    pub(super) writable: [&'a str; 2],
    pub(super) owner_and_mode: &'a dyn Fn(&Path) -> Option<(u32, u32)>,
}

/// [`locate_program`] on Linux and macOS.
pub(super) fn search(bin: &str, path: &OsStr, asker: &Asker<'_>) -> Located {
    let found: Vec<(PathBuf, PathBuf, Option<String>)> = candidates(bin, path)
        .map(|(folder, file)| {
            let trusted = folder
                .is_absolute()
                .then(|| trusted_at(&folder, bin, asker))
                .flatten();
            let real = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            (file, real, trusted)
        })
        .collect();
    let Some((index, (_, real, Some(path)))) = found
        .iter()
        .enumerate()
        .find(|(_, (_, _, trusted))| trusted.is_some())
    else {
        return found.first().map_or(Located::Missing, |(file, _, _)| {
            Located::Untrusted(shown(file))
        });
    };
    let others = if bin == INNER { found.len() } else { index };
    Located::At {
        path: path.clone(),
        passed_over: found
            .iter()
            .take(others)
            .find(|(_, other, _)| other != real)
            .map(|(file, _, _)| shown(file)),
    }
}

/// Each folder of PATH that has a `bin` this user can start, with the file's path there.
fn candidates(bin: &str, path: &OsStr) -> impl Iterator<Item = (PathBuf, PathBuf)> {
    std::env::split_paths(path).filter_map(move |folder| {
        let folder = if folder.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            folder
        };
        let file = folder.join(bin);
        startable(&file).then_some((folder, file))
    })
}

fn shown(file: &Path) -> String {
    file.to_string_lossy().into_owned()
}

/// Whether this user can start the file at `file`, as `Bun.which` and `execvp` ask.
fn startable(file: &Path) -> bool {
    #[cfg(unix)]
    let allowed = rustix::fs::access(file, rustix::fs::Access::EXEC_OK).is_ok();
    #[cfg(not(unix))]
    let allowed = true;
    allowed && file.is_file()
}

/// The path to start `bin` of the folder `folder` by, when the asker can change neither it nor what it leads to.
fn trusted_at(folder: &Path, bin: &str, asker: &Asker<'_>) -> Option<String> {
    // Without both folders it cannot be told what the sandbox leaves writable.
    if !asker.writable.iter().all(|w| Path::new(w).is_absolute()) {
        return None;
    }
    let folder = std::fs::canonicalize(folder).ok()?;
    let file = std::fs::canonicalize(folder.join(bin)).ok()?;
    let writable = asker.writable.map(real_or);
    let safe = [folder.as_path(), file.as_path(), file.parent()?]
        .into_iter()
        .all(|path| {
            let inside = asker.euid == 0 && writable.iter().any(|w| path.starts_with(w));
            !inside
                && (asker.owner_and_mode)(path)
                    .is_some_and(|(owner, mode)| out_of_reach(owner, mode, asker.euid))
        });
    if !safe {
        return None;
    }
    folder.join(bin).into_os_string().into_string().ok()
}

/// Whether the user `euid` cannot write a file or folder of this owner and mode: it is closed to group and
/// others, and it belongs to somebody else. Root can write anything, so for root it must be root's own.
pub(super) fn out_of_reach(owner: u32, mode: u32, euid: u32) -> bool {
    mode & 0o022 == 0 && if euid == 0 { owner == 0 } else { owner != euid }
}

/// The user this process acts as.
fn euid() -> u32 {
    #[cfg(unix)]
    let euid = rustix::process::geteuid().as_raw();
    // No owner can be asked here, so nothing is trusted whoever asks.
    #[cfg(not(unix))]
    let euid = 0;
    euid
}

fn owner_and_mode(path: &Path) -> Option<(u32, u32)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(path).ok().map(|m| (m.uid(), m.mode()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}
