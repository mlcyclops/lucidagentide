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
/// `unchanged` is asked directly before the file changes, again before each further try; `false` writes nothing and
/// gives `false`.
///
/// A file that a replacement would change in another way is written where it is: one with a second name, an ACL or
/// extended attributes, one whose folder takes no new file, and on Windows one that another program holds open.
///
/// # Errors
///
/// As a plain write: no such right, a folder, no space.
pub fn replace_file(
    path: &Path,
    data: &[u8],
    mut unchanged: impl FnMut() -> bool,
) -> io::Result<bool> {
    let target = link_target(path);
    let old = match std::fs::metadata(&target) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // A file the user may not write stays as it is: a rename would replace it all the same. Nor may one that cannot be
    // read: nobody could say whether it changed.
    if old.is_some() {
        OpenOptions::new().read(true).write(true).open(&target)?;
    }
    if old.is_some() && (second_name(&target)? || carries_more(&target)) {
        return write_in_place(&target, data, unchanged);
    }
    let name = target
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_string_lossy();
    // By bytes, which is what the file system counts.
    let name = &name[..name.floor_char_boundary(64)];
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
    // A folder with a default ACL gives it to the new file, which could then reach more people than the old one.
    #[cfg(unix)]
    if old.is_some() && carries_more(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return write_in_place(&target, data, unchanged);
    }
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
        // Who held the file may have written to it before it came free.
        let mut again = false;
        let renamed = with_retry(|| {
            if std::mem::replace(&mut again, true) && !unchanged() {
                return Ok(false);
            }
            put_in_place(&tmp, &target, old.as_ref()).map(|()| true)
        });
        match renamed {
            Err(e) if old.is_some() && (cfg!(windows) || held(&e)) => {
                write_in_place(&target, data, &mut unchanged)
            }
            renamed => renamed,
        }
    })();
    // Nothing is there after a rename.
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Whether the file at `path` is also known by another name, which a replacement would leave with the old text.
#[cfg(unix)]
fn second_name(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    Ok(std::fs::metadata(path)?.nlink() > 1)
}

#[cfg(windows)]
fn second_name(path: &Path) -> io::Result<bool> {
    Ok(link_count(path)? > 1)
}

/// Windows copies these itself when it replaces a file.
#[cfg(windows)]
fn carries_more(_: &Path) -> bool {
    false
}

/// Whether the file at `path` has an ACL or extended attributes, which a replacement would not have. True where
/// the system cannot be asked.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn carries_more(path: &Path) -> bool {
    let mut names = [0_u8; 4096];
    let listed = match rustix::fs::listxattr(path, &mut names[..]) {
        Ok(length) => names[..length].split(|b| *b == 0).any(|name| {
            // A new file gets these by itself.
            !name.is_empty() && name != b"security.selinux" && name != b"com.apple.provenance"
        }),
        // A file system without attributes, as against a list too long to hold.
        Err(e) => e == rustix::io::Errno::RANGE,
    };
    listed || has_acl(path)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn carries_more(_: &Path) -> bool {
    true
}

/// Linux keeps an ACL as an extended attribute.
#[cfg(target_os = "linux")]
fn has_acl(_: &Path) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn has_acl(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;

    unsafe extern "C" {
        fn acl_get_file(
            path: *const std::ffi::c_char,
            kind: std::ffi::c_int,
        ) -> *mut std::ffi::c_void;
        fn acl_free(object: *mut std::ffi::c_void) -> std::ffi::c_int;
    }
    const ACL_TYPE_EXTENDED: std::ffi::c_int = 0x100;

    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return true;
    };
    // SAFETY: `path` ends with a zero byte and lives through the call.
    let acl = unsafe { acl_get_file(path.as_ptr(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return false;
    }
    // SAFETY: `acl` is what `acl_get_file` gave, freed once.
    unsafe { acl_free(acl) };
    true
}

/// Renames `tmp` onto `target`. On Windows a target that is there keeps its ACL, attributes and named streams.
#[cfg(not(windows))]
fn put_in_place(tmp: &Path, target: &Path, _: Option<&std::fs::Metadata>) -> io::Result<()> {
    std::fs::rename(tmp, target)
}

#[cfg(windows)]
fn put_in_place(tmp: &Path, target: &Path, old: Option<&std::fs::Metadata>) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

    if old.is_none() {
        return std::fs::rename(tmp, target);
    }
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (to, from) = (wide(target), wide(tmp));
    // SAFETY: both names end with a zero and live through the call; the rest is not used.
    let done = unsafe {
        ReplaceFileW(
            to.as_ptr(),
            from.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if done == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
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

/// Whether the open `file` is the file at `path`.
///
/// # Errors
///
/// One of them cannot be asked.
#[cfg(unix)]
pub fn same_file(file: &std::fs::File, path: &std::path::Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    let (open, there) = (file.metadata()?, std::fs::metadata(path)?);
    Ok((open.dev(), open.ino()) == (there.dev(), there.ino()))
}

/// Whether the open `file` is the file at `path`.
///
/// # Errors
///
/// One of them cannot be opened or asked.
#[cfg(windows)]
pub fn same_file(file: &std::fs::File, path: &std::path::Path) -> std::io::Result<bool> {
    let id = |file: &std::fs::File| {
        about(file).map(|a| (a.dwVolumeSerialNumber, a.nFileIndexHigh, a.nFileIndexLow))
    };
    Ok(id(file)? == id(&std::fs::File::open(path)?)?)
}

#[cfg(windows)]
fn about(
    file: &std::fs::File,
) -> std::io::Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open, and `about` is room for the answer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut about) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(about)
}

/// How many names the file at `path` has.
///
/// # Errors
///
/// It cannot be opened or asked.
#[cfg(windows)]
pub fn link_count(path: &std::path::Path) -> std::io::Result<u32> {
    Ok(about(&std::fs::File::open(path)?)?.nNumberOfLinks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_a_second_name_changes_under_both() {
        let dir = std::env::temp_dir().join(format!("lucid-replace-two-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (file, other) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&file, "one").expect("written");
        std::fs::hard_link(&file, &other).expect("a second name");
        assert!(replace_file(&file, b"two", || true).expect("written"));
        assert_eq!(std::fs::read_to_string(&other).expect("there"), "two");
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    /// Another program holds the file while it is saved, and writes to it.
    #[cfg(windows)]
    #[test]
    fn a_file_that_changed_while_it_was_held_is_left_alone() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = std::env::temp_dir().join(format!("lucid-replace-told-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").expect("written");
        // Others may read and write it, but not replace it.
        let mut options = OpenOptions::new();
        let mut held = Some(options.write(true).share_mode(3).open(&file).expect("open"));
        let mut asked = 0;
        let replaced = replace_file(&file, b"mine", || {
            asked += 1;
            if asked == 2 {
                let mut held = held.take().expect("still held");
                std::io::Write::write_all(&mut held, b"theirs").expect("written");
            }
            std::fs::read_to_string(&file).expect("readable") == "one"
        });
        assert!(!replaced.expect("asked"), "asked {asked} times");
        assert_eq!(std::fs::read_to_string(&file).expect("there"), "theirs");
        std::fs::remove_dir_all(&dir).expect("removed");
    }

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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lucid-replace-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_link_with_dots_is_followed_from_the_folder_it_is_in() {
        use std::os::unix::fs::symlink;

        let dir = scratch("dots");
        std::fs::create_dir_all(dir.join("real/deep/dir")).expect("dirs");
        std::fs::write(dir.join("real/deep/b.txt"), "old").expect("made");
        std::fs::write(dir.join("b.txt"), "other").expect("made");
        symlink("real/deep/dir", dir.join("short")).expect("linked folder");
        symlink("../b.txt", dir.join("real/deep/dir/a.txt")).expect("linked file");
        assert!(replace_file(&dir.join("short/a.txt"), b"mine", || true).expect("saved"));
        assert_eq!(
            std::fs::read_to_string(dir.join("real/deep/b.txt")).expect("linked"),
            "mine"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("b.txt")).expect("beside"),
            "other"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_name_and_attributes_stay() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = scratch("kept");
        let (file, other, marked) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("m.txt"));
        std::fs::write(&file, "one").expect("made");
        std::fs::hard_link(&file, &other).expect("second name");
        assert!(replace_file(&file, b"two", || true).expect("saved"));
        assert_eq!(std::fs::read_to_string(&other).expect("other name"), "two");

        std::fs::write(&marked, "one").expect("made");
        rustix::fs::setxattr(&marked, "user.tag", b"x", rustix::fs::XattrFlags::empty())
            .expect("marked");
        let inode = std::fs::metadata(&marked).expect("there").ino();
        assert!(replace_file(&marked, b"two", || true).expect("saved"));
        assert_eq!(std::fs::metadata(&marked).expect("there").ino(), inode);
        let mut value = [0_u8; 8];
        let length = rustix::fs::getxattr(&marked, "user.tag", &mut value[..]).expect("kept");
        assert_eq!(&value[..length], b"x");
        assert!(!replace_file(&marked, b"three", || false).expect("asked"));
        assert_eq!(std::fs::read_to_string(&marked).expect("text"), "two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder whose default ACL names a user must not give that user a replaced file.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_default_acl_of_the_folder_reaches_no_saved_file() {
        let dir = scratch("default-acl");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").expect("made");
        // Version 2, then tag, permissions and id of each entry: the owner, a named user, the group, the mask, others.
        let uid = rustix::process::getuid().as_raw();
        let mut acl = 2_u32.to_le_bytes().to_vec();
        for (tag, perm, id) in [
            (0x01_u16, 7_u16, u32::MAX),
            (0x02, 7, uid),
            (0x04, 5, u32::MAX),
            (0x10, 7, u32::MAX),
            (0x20, 5, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        let flags = rustix::fs::XattrFlags::empty();
        rustix::fs::setxattr(&dir, "system.posix_acl_default", &acl, flags).expect("set");
        assert!(replace_file(&file, b"two", || true).expect("saved"));
        assert!(!carries_more(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_the_user_may_not_write_stays() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = scratch("read-only");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").expect("made");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).expect("set");
        // root may write it all the same.
        if OpenOptions::new().write(true).open(&file).is_err() {
            assert!(replace_file(&file, b"two", || true).is_err());
            assert_eq!(std::fs::read_to_string(&file).expect("text"), "one");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_name_of_wide_letters_can_be_saved() {
        let dir = scratch("long");
        let file = dir.join("\u{1F600}".repeat(62));
        std::fs::write(&file, "one").expect("made");
        assert!(replace_file(&file, b"two", || true).expect("saved"));
        assert_eq!(std::fs::read_to_string(&file).expect("text"), "two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_files_own_acl_entry_stays() {
        let dir = scratch("acl");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").expect("made");
        let icacls = |args: &[&str]| {
            let out = std::process::Command::new("icacls")
                .arg(&file)
                .args(args)
                .output()
                .expect("icacls runs");
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        // Authenticated Users may read.
        icacls(&["/grant", "*S-1-5-11:R"]);
        let before = icacls(&[]);
        assert!(replace_file(&file, b"two", || true).expect("saved"));
        assert_eq!(std::fs::read_to_string(&file).expect("text"), "two");
        assert_eq!(icacls(&[]), before);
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
