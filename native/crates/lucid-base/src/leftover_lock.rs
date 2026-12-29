// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Electron's lock in the data folder that was left over by a hard end (`docs/parity/common-lock.md`, "The button"):
//! who holds it, and the removal the user asks for with **Clean up and start**. Linux and macOS only: Windows has no
//! such files, and [`find`] never finds any there.
//!
//! The lock is three links: `SingletonLock` leads to `<host>-<pid>`, `SingletonSocket` to the holder's socket, and
//! `SingletonCookie` to a number. Its files are removed only when the holder is surely gone: it ran on this computer,
//! no process has its number (or one that started after the lock was made), and nobody answers on the socket.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The link that names the holder. Without it nobody holds the lock.
pub const LOCK: &str = "SingletonLock";
/// The link to the holder's socket.
pub const SOCKET: &str = "SingletonSocket";
/// The link with the holder's number for that socket.
pub const COOKIE: &str = "SingletonCookie";

/// Who holds a lock that is there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a caller must say something for every holder, not catch one with a wildcard"
)]
pub enum Holder {
    /// The process that made it is gone: the files may be removed.
    Gone {
        /// The number it had.
        pid: i32,
    },
    /// A process on this computer holds it.
    Running {
        /// Its number.
        pid: i32,
    },
    /// Another computer made it, on a home folder on a network say. Never removed.
    OtherMachine {
        /// Its host name.
        host: String,
        /// The number of the process there.
        pid: i32,
    },
    /// It cannot be told whether somebody still holds it.
    Unknown {
        /// The process the lock names, when it can be read.
        pid: Option<i32>,
        /// What could not be decided.
        why: String,
    },
}

/// One file of the lock, as it was when it was looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    path: PathBuf,
    /// Device and inode.
    file: (u64, u64),
    modified: SystemTime,
    /// Where the link leads; `None` for something that is no link.
    target: Option<PathBuf>,
}

impl Seen {
    fn of(path: PathBuf) -> io::Result<Self> {
        let m = std::fs::symlink_metadata(&path)?;
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::MetadataExt;
            (m.dev(), m.ino())
        };
        #[cfg(not(unix))]
        let file = (0, 0);
        let target = if m.file_type().is_symlink() {
            Some(std::fs::read_link(&path)?)
        } else {
            None
        };
        Ok(Self {
            modified: m.modified()?,
            path,
            file,
            target,
        })
    }
}

/// A lock that was found in the data folder.
#[derive(Debug, Clone)]
pub struct Leftover {
    folder: PathBuf,
    holder: Holder,
    /// `SingletonLock` first, then the other two as far as they are there.
    files: Vec<Seen>,
}

/// Why [`Leftover::clean`] did not clear the way. The app must not start.
#[derive(Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a caller must say something for each, not catch one with a wildcard"
)]
pub enum Refusal {
    /// The files are no longer the ones that were checked: another program was faster.
    Faster,
    /// A file could not be removed.
    Failed(PathBuf, io::Error),
}

/// The lock in `folder`, or `None` when there is none. Always `None` on Windows.
pub fn find(folder: &Path) -> Option<Leftover> {
    if cfg!(windows) {
        return None;
    }
    let lock = folder.join(LOCK);
    let (holder, first) = match Seen::of(lock.clone()) {
        Ok(seen) => (judge(folder, &seen), Some(seen)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            let why = format!("{} cannot be read: {e}", lock.display());
            (unknown(None, why), None)
        }
    };
    let mut files: Vec<Seen> = first.into_iter().collect();
    files.extend(
        [SOCKET, COOKIE]
            .into_iter()
            .filter_map(|name| Seen::of(folder.join(name)).ok()),
    );
    Some(Leftover {
        folder: folder.to_path_buf(),
        holder,
        files,
    })
}

fn unknown(pid: Option<i32>, why: String) -> Holder {
    Holder::Unknown { pid, why }
}

/// The host and process of a lock that leads to `<host>-<pid>`.
#[cfg(unix)]
fn named(target: &Path) -> Option<(&str, i32)> {
    let (host, pid) = target.to_str()?.rsplit_once('-')?;
    let pid: i32 = pid.parse().ok()?;
    (!host.is_empty() && pid > 0).then_some((host, pid))
}

#[cfg(not(unix))]
fn judge(_folder: &Path, _lock: &Seen) -> Holder {
    unknown(None, "this system has no such lock".to_owned())
}

#[cfg(unix)]
fn judge(folder: &Path, lock: &Seen) -> Holder {
    let Some((host, pid)) = lock.target.as_deref().and_then(named) else {
        return unknown(None, "it names no computer and process".to_owned());
    };
    if host.as_bytes() != rustix::system::uname().nodename().to_bytes() {
        return Holder::OtherMachine {
            host: host.to_owned(),
            pid,
        };
    }
    if crate::processes::pid_alive(pid.into()) {
        let Some(started) = started(pid) else {
            return unknown(
                Some(pid),
                format!("when process {pid} started cannot be read"),
            );
        };
        // The margin covers the whole seconds in which Linux says when it booted. Too large only means no button.
        if started <= lock.modified + std::time::Duration::from_secs(2) {
            return Holder::Running { pid };
        }
    }
    match probe(&folder.join(SOCKET)) {
        Ok(false) => Holder::Gone { pid },
        Ok(true) => unknown(
            Some(pid),
            "a program still answers on its socket".to_owned(),
        ),
        Err(e) => unknown(Some(pid), format!("its socket cannot be asked: {e}")),
    }
}

/// When process `pid` started, in whole seconds as the process list has it; `None` when the system does not say.
#[cfg(unix)]
fn started(pid: i32) -> Option<SystemTime> {
    let pid = u32::try_from(pid).ok()?;
    // On Linux the number of a thread counts too, which the list does not have.
    #[cfg(target_os = "linux")]
    let ms = crate::processes::start_ms(pid).ok()?;
    #[cfg(target_os = "macos")]
    let ms = crate::processes::list(Some(pid))
        .ok()?
        .first()?
        .started_at?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let ms: f64 = {
        let _ = pid;
        return None;
    };
    let since_1970 = std::time::Duration::try_from_secs_f64(ms / 1000.0).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(since_1970)
}

/// Whether somebody listens on the socket behind `link`. Does not wait: a full queue counts as somebody.
#[cfg(unix)]
fn probe(link: &Path) -> io::Result<bool> {
    use rustix::io::Errno;
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketType, connect, socket};
    // The address of a socket is short, so follow the link here and not in the kernel.
    let path = std::fs::read_link(link).map_or_else(
        |_| link.to_path_buf(),
        |to| link.parent().map_or_else(|| to.clone(), |p| p.join(&to)),
    );
    let address = SocketAddrUnix::new(&path)?;
    let s = socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
    rustix::io::ioctl_fionbio(&s, true)?;
    match connect(&s, &address) {
        Ok(()) | Err(Errno::AGAIN | Errno::INPROGRESS) => Ok(true),
        Err(Errno::CONNREFUSED | Errno::NOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

impl Leftover {
    /// Who holds the lock. [`Holder::Gone`] is the only one that [`Self::clean`] may be offered for.
    pub fn holder(&self) -> &Holder {
        &self.holder
    }

    /// The full paths of the files that are there, the lock first.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|f| f.path.as_path())
    }

    /// Looks again, and removes these files when the holder is still gone and they are still the ones that were seen.
    /// Of several callers for one lock, at most one succeeds: only one can take `SingletonLock` away.
    ///
    /// # Errors
    /// [`Refusal`]: the app must not start.
    pub fn clean(&self) -> Result<(), Refusal> {
        self.clean_with(|| {})
    }

    /// [`Self::clean`], with `removed` between the removal and the last look, for its test.
    fn clean_with(&self, removed: impl FnOnce()) -> Result<(), Refusal> {
        let now = find(&self.folder).ok_or(Refusal::Faster)?;
        if !matches!(now.holder, Holder::Gone { .. }) || now.files != self.files {
            return Err(Refusal::Faster);
        }
        for file in &self.files {
            match take_away(file) {
                Ok(true) => {}
                Ok(false) => return Err(Refusal::Faster),
                Err(e) => return Err(Refusal::Failed(file.path.clone(), e)),
            }
        }
        removed();
        match std::fs::symlink_metadata(self.folder.join(LOCK)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            _ => Err(Refusal::Faster),
        }
    }
}

/// Removes the file if it is still the one that was seen; false when it is gone or another one, which then stays.
///
/// No system removes a name only if it still leads to the same file. So the file is moved to a name of our own first,
/// which is one step, looked at there, and put back under its name when it is not ours to remove.
fn take_away(seen: &Seen) -> io::Result<bool> {
    let mut aside = seen.path.clone().into_os_string();
    aside.push(format!(".{}.removing", std::process::id()));
    let aside = PathBuf::from(aside);
    // A rename replaces what has the new name already.
    if std::fs::symlink_metadata(&aside).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    match std::fs::rename(&seen.path, &aside) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    }
    let now = Seen::of(aside.clone())?;
    let ours = (now.file, now.modified, &now.target) == (seen.file, seen.modified, &seen.target);
    if !ours {
        // Making a name never replaces what somebody has made under it since.
        match put_back(&aside, &now, &seen.path) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    std::fs::remove_file(&aside)?;
    Ok(ours)
}

/// Gives `name` back to what was moved `aside`. A link is made again from its text, which every file system with links
/// can do; hard links to links are not to be had everywhere.
fn put_back(aside: &Path, was: &Seen, name: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(to) = &was.target {
        return std::os::unix::fs::symlink(to, name);
    }
    #[cfg(not(unix))]
    let _ = was;
    std::fs::hard_link(aside, name)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucid-take-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    #[test]
    fn a_lock_made_during_the_removal_means_somebody_was_faster() {
        let d = folder("faster");
        let lock = d.join(LOCK);
        let host = rustix::system::uname()
            .nodename()
            .to_string_lossy()
            .into_owned();
        // No system gives a process this number.
        symlink(format!("{host}-2147483646"), &lock).expect("link");
        let found = find(&d).expect("found");
        let got = found.clean_with(|| symlink("new-1", &lock).expect("another takes it"));
        assert!(matches!(got, Err(Refusal::Faster)), "{got:?}");
        assert_eq!(std::fs::read_link(&lock).expect("kept"), Path::new("new-1"));
        std::fs::remove_dir_all(d).expect("cleanup");
    }

    #[test]
    fn a_link_that_changed_after_the_check_stays() {
        let d = folder("changed");
        let lock = d.join(LOCK);
        symlink("host-1", &lock).expect("link");
        let seen = Seen::of(lock.clone()).expect("seen");
        std::fs::remove_file(&lock).expect("remove");
        symlink("host-2", &lock).expect("another");
        assert!(!take_away(&seen).expect("take"), "not the one seen");
        assert_eq!(
            std::fs::read_link(&lock).expect("kept"),
            Path::new("host-2")
        );
        assert_eq!(
            std::fs::read_dir(&d).expect("list").count(),
            1,
            "nothing left aside"
        );
        std::fs::remove_dir_all(d).expect("cleanup");
    }

    #[test]
    fn a_file_under_the_name_aside_is_not_replaced() {
        let d = folder("aside-taken");
        let lock = d.join(LOCK);
        symlink("host-1", &lock).expect("link");
        let seen = Seen::of(lock.clone()).expect("seen");
        let aside = d.join(format!("{LOCK}.{}.removing", std::process::id()));
        std::fs::write(&aside, "somebody else's").expect("file");
        let got = take_away(&seen).expect_err("the name is taken");
        assert_eq!(got.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read_link(&lock).expect("kept"),
            Path::new("host-1")
        );
        assert_eq!(
            std::fs::read_to_string(&aside).expect("kept"),
            "somebody else's"
        );
        std::fs::remove_dir_all(d).expect("cleanup");
    }

    #[test]
    fn a_new_link_with_the_same_text_stays() {
        let d = folder("same-text");
        let lock = d.join(LOCK);
        symlink("host-1", &lock).expect("link");
        let seen = Seen::of(lock.clone()).expect("seen");
        // Made while the first still exists, so it cannot get the same inode.
        symlink("host-1", d.join("next")).expect("another");
        std::fs::rename(d.join("next"), &lock).expect("replace");
        assert!(!take_away(&seen).expect("take"), "not the one seen");
        assert!(std::fs::symlink_metadata(&lock).is_ok(), "kept");
        std::fs::remove_dir_all(d).expect("cleanup");
    }
}
