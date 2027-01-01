// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The crash-safe write shared by the settings store and the engine vault (port of `desktop/atomic_file.ts)`:
//! temp file + fsync + rename, so a reader sees the old bytes or the new bytes, never a torn file, and the
//! result is user-only (0600; best effort on Windows).

use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// errno name of a raw OS error, the way node sets `err.code`; None for errors without an OS code.
pub fn err_code(e: &io::Error) -> Option<&'static str> {
    let raw = e.raw_os_error()?;
    #[cfg(unix)]
    let code = match raw {
        1 => "EPERM",
        2 => "ENOENT",
        13 => "EACCES",
        16 => "EBUSY",
        17 => "EEXIST",
        18 => "EXDEV",
        _ => return None,
    };
    // Windows codes as libuv maps them.
    #[cfg(windows)]
    let code = match raw {
        5 => "EPERM",
        32 | 33 => "EBUSY",
        2 | 3 => "ENOENT",
        80 | 183 => "EEXIST",
        17 => "EXDEV",
        _ => return None,
    };
    Some(code)
}

/// Windows briefly refuses an open or a rename while another handle holds the file; retry a few times.
pub const RETRYABLE: [&str; 3] = ["EPERM", "EBUSY", "EACCES"];

/// Call `op`; on a retryable error sleep 15 ms and retry, at most 10 calls in all.
///
/// # Errors
/// The last error of `op`, or its first non-retryable one.
pub fn with_retry<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if attempt >= 9 || !err_code(&e).is_some_and(|c| RETRYABLE.contains(&c)) {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(15));
                attempt += 1;
            }
        }
    }
}

/// Stat of a written file (TS `{ mtimeMs, size }`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WriteStat {
    /// Modification time, epoch ms.
    pub mtime_ms: f64,
    /// Size in bytes.
    pub size: u64,
}

/// Is `name` one that [`write_atomic`] gives the temporary file of a file called `file`:
/// `<file>.<pid>.<8 hex digits>.tmp`? A process that ends before the rename leaves such a file.
pub fn is_temp_name(name: &str, file: &str) -> bool {
    let middle = name
        .strip_prefix(file)
        .and_then(|r| r.strip_prefix('.'))
        .and_then(|r| r.strip_suffix(".tmp"));
    middle
        .and_then(|m| m.split_once('.'))
        .is_some_and(|(pid, random)| {
            !pid.is_empty()
                && pid.bytes().all(|b| b.is_ascii_digit())
                && random.len() == 8
                && random
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// Write `data` to `path` atomically; the stat is of the written file (rename keeps mtime and size).
///
/// # Errors
/// Any I/O error opening, writing, syncing, stating or renaming; the temp file is removed.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<WriteStat> {
    write_atomic_with(path, data, |from, to| std::fs::rename(from, to))
}

/// [`write_atomic`] with an injectable `rename`, so a test can refuse it on cue.
///
/// # Errors
/// As [`write_atomic`].
pub fn write_atomic_with(
    path: &Path,
    data: &[u8],
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<WriteStat> {
    // The 8-hex suffix is random per call (the TS: randomUUID().slice(0, 8)).
    // Keep the low 32 bits of the random hash (masked, so the conversion always succeeds).
    let suffix = u32::try_from(
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
            & u64::from(u32::MAX),
    )
    .unwrap_or(0);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.{suffix:08x}.tmp", std::process::id()));
    let tmp = std::path::PathBuf::from(name);
    let file = create_temp(&tmp)?;
    let result = (|| {
        let st = {
            let mut f = file;
            f.write_all(data)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600)); // best effort
            }
            f.sync_all()?;
            let meta = f.metadata()?;
            // JS `mtimeMs` is a Number: seconds widen to f64 exactly as Node does.
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "u64 seconds to f64 is the JS Number mtimeMs math"
            )]
            let secs_ms =
                |d: Duration| d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6;
            let mtime_ms = match meta.modified()?.duration_since(UNIX_EPOCH) {
                Ok(d) => secs_ms(d),
                Err(e) => -secs_ms(e.duration()),
            };
            WriteStat {
                mtime_ms,
                size: meta.len(),
            }
        };
        with_retry(|| rename(&tmp, path))?;
        Ok(st)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp); // already renamed
    }
    result
}

/// Creates the temporary file, for the user alone. Whatever is at its name already, a link too, is an error
/// and stays.
fn create_temp(tmp: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(tmp)
}

/// The file a path leads to: a link stays a link, its target is what is replaced.
fn link_target(path: &Path) -> PathBuf {
    let mut target = path.to_owned();
    for _ in 0..32 {
        let Ok(next) = std::fs::read_link(&target) else {
            break;
        };
        target = target
            .parent()
            .map_or_else(|| next.clone(), |parent| parent.join(&next));
    }
    target
}

/// Gives `file` the owner and group of `old`. `false` when they cannot be given.
#[cfg(unix)]
fn keep_owner(file: &File, old: &std::fs::Metadata) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    let made = file.metadata()?;
    Ok((made.uid(), made.gid()) == (old.uid(), old.gid())
        || std::os::unix::fs::fchown(file, Some(old.uid()), Some(old.gid())).is_ok())
}

/// Windows keeps no such owner.
#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "the shape of the unix one")]
fn keep_owner(_: &File, _: &std::fs::Metadata) -> io::Result<bool> {
    Ok(true)
}

/// Replaces the content of a user's file, or makes it. The new content is written beside the file and renamed onto it,
/// so the file holds the old or the new content at every moment. Mode and owner stay, and a link stays a link.
/// `unchanged` is asked directly before the file changes; `false` writes nothing and gives `false`.
///
/// A file that cannot be replaced is written where it is: one whose folder takes no new file, and on Windows one that
/// another program holds open.
///
/// # Errors
///
/// As a plain write: no such right, a folder, no space.
pub fn replace_file(
    path: &Path,
    data: &[u8],
    unchanged: impl FnOnce() -> bool,
) -> io::Result<bool> {
    let target = link_target(path);
    let old = match std::fs::metadata(&target) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // A file the user may not write stays as it is: a rename would replace it all the same.
    if old.is_some() {
        OpenOptions::new().write(true).open(&target)?;
    }
    let name: String = target
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_string_lossy()
        .chars()
        .take(64)
        .collect();
    let suffix = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
        & u64::from(u32::MAX);
    let tmp = target.with_file_name(format!(".{name}.{suffix:08x}.tmp"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(
        &mut options,
        if old.is_some() { 0o600 } else { 0o666 },
    );
    let mut file = match options.open(&tmp) {
        Ok(file) => file,
        Err(e) if old.is_some() && e.kind() == io::ErrorKind::PermissionDenied => {
            return write_in_place(&target, data, unchanged);
        }
        Err(e) => return Err(e),
    };
    let result = (|| {
        file.write_all(data)?;
        let owned = match &old {
            Some(old) => {
                let owned = keep_owner(&file, old)?;
                let _ = file.set_permissions(old.permissions()); // best effort
                owned
            }
            None => true,
        };
        file.sync_all()?;
        drop(file);
        if !unchanged() {
            return Ok(false);
        }
        // Another user's file that cannot be given back to them is written where it is, and stays theirs.
        if !owned {
            std::fs::write(&target, data)?;
            return Ok(true);
        }
        match with_retry(|| std::fs::rename(&tmp, &target)) {
            Err(e) if old.is_some() && held(&e) => {
                std::fs::write(&target, data)?;
                Ok(true)
            }
            renamed => renamed.map(|()| true),
        }
    })();
    // Nothing is there after a rename.
    let _ = std::fs::remove_file(&tmp);
    result
}

fn write_in_place(
    target: &Path,
    data: &[u8],
    unchanged: impl FnOnce() -> bool,
) -> io::Result<bool> {
    if !unchanged() {
        return Ok(false);
    }
    std::fs::write(target, data)?;
    Ok(true)
}

/// Whether a rename failed because of who holds or may change the file.
fn held(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || matches!(err_code(e), Some("EBUSY" | "EPERM"))
}

/// How many names the file at `path` has.
///
/// # Errors
///
/// It cannot be opened or asked.
#[cfg(windows)]
pub fn link_count(path: &std::path::Path) -> std::io::Result<u32> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let file = std::fs::File::open(path)?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open, and `about` is room for the answer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut about) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(about.nNumberOfLinks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_file_is_left_alone_when_it_changed_meanwhile() {
        let dir = std::env::temp_dir().join(format!("lucid-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("a.txt");
        assert!(replace_file(&file, b"one", || true).expect("made"));
        assert!(!replace_file(&file, b"two", || false).expect("asked"));
        assert_eq!(std::fs::read_to_string(&file).expect("kept"), "one");
        assert!(replace_file(&file, b"three", || true).expect("replaced"));
        assert_eq!(std::fs::read_to_string(&file).expect("new"), "three");
        assert_eq!(std::fs::read_dir(&dir).expect("listed").count(), 1);
        replace_file(&dir, b"x", || true).expect_err("a folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A program that opens a file without leave to delete or rename it, as many on Windows do.
    #[cfg(windows)]
    #[test]
    fn a_held_file_is_written_where_it_is() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let dir = std::env::temp_dir().join(format!("lucid-replace-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").expect("made");
        // FILE_SHARE_READ and FILE_SHARE_WRITE.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&file)
            .expect("held");
        assert!(replace_file(&file, b"two", || true).expect("saved"));
        assert_eq!(std::fs::read_to_string(&file).expect("new"), "two");
        assert_eq!(std::fs::read_dir(&dir).expect("listed").count(), 1);
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_in_a_folder_that_takes_no_new_one_is_still_saved() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!("lucid-replace-ro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").expect("made");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("set");
        assert!(replace_file(&file, b"two", || true).expect("saved"));
        assert!(!replace_file(&file, b"three", || false).expect("asked"));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("set");
        assert_eq!(std::fs::read_to_string(&file).expect("new"), "two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_temporary_file_is_always_a_new_one() {
        let dir = std::env::temp_dir().join(format!("lucid-temp-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (tmp, other) = (dir.join("a.1.00000000.tmp"), dir.join("other"));
        std::fs::write(&tmp, "there").expect("file");
        let e = create_temp(&tmp).expect_err("something is there");
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&tmp).expect("kept"), "there");
        std::fs::remove_file(&tmp).expect("removed");
        #[cfg(unix)]
        for there in [true, false] {
            if there {
                std::fs::write(&other, "mine").expect("file");
            }
            std::os::unix::fs::symlink(&other, &tmp).expect("link");
            create_temp(&tmp).expect_err("a link is there");
            assert_eq!(other.exists(), there);
            std::fs::remove_file(&tmp).expect("removed");
            let _ = std::fs::remove_file(&other);
        }
        create_temp(&tmp).expect("new");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!other.exists());
    }

    #[test]
    fn a_temporary_name_is_known_by_its_form() {
        assert!(is_temp_name(".env.12.0123abcd.tmp", ".env"));
        for other in [
            ".env",
            ".env.12.0123abc.tmp",
            ".env.12.0123ABCD.tmp",
            ".env..0123abcd.tmp",
            ".env.local.12.0123abcd.tmp",
            ".env.12.0123abcd.tmp~",
        ] {
            assert!(!is_temp_name(other, ".env"), "{other}");
        }
    }
}
