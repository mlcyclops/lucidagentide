// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A real folder held open, and the plain files directly in it: the file rules of `desktop/goal_memory.ts`
//! (ADR-0845). A folder or file that is a link is refused, a file must be regular, and one opened to append or about
//! to be replaced must have a single name.
//!
//! The folder is found once. On Unix every call then goes through its descriptor; on Windows the open handle keeps
//! the folder from being renamed or removed. Either way a path that changes meanwhile leads nowhere else.

use std::fs::{File, FileTimes};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

/// The most bytes read of one file.
pub(crate) const READ_CAP: u64 = 8 * 1024 * 1024;

pub(crate) fn refused(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why)
}

/// What to do about a folder that is not there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    Create,
    Fail,
}

/// Whether a folder may be a link.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Links {
    Follow,
    Refuse,
}

/// How a file is opened.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Open {
    Read,
    /// Read, and write at the end.
    Append,
    AppendOrCreate,
}

/// What a name stands for, the name itself never followed.
pub(crate) struct Info {
    regular: bool,
    links: u64,
    /// Volume and file.
    id: (i128, i128),
}

impl Info {
    /// A regular file with one name.
    fn single(&self) -> bool {
        self.regular && self.links == 1
    }
}

#[cfg(unix)]
mod os {
    use super::{Info, Links, Missing, Open, refused};
    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags};
    use std::fs::File;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::path::{Path, PathBuf};

    pub(crate) struct PlainDir {
        fd: OwnedFd,
        pub(super) path: PathBuf,
    }

    const DIR: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC);
    /// A FIFO or device returns at once; the type check then refuses it.
    const FILE: OFlags = OFlags::NOFOLLOW
        .union(OFlags::NONBLOCK)
        .union(OFlags::NOCTTY)
        .union(OFlags::CLOEXEC);
    const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);

    fn info(stat: &rustix::fs::Stat) -> Info {
        // The field types differ between systems.
        fn wide(n: impl Into<i128>) -> i128 {
            n.into()
        }
        Info {
            regular: FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile,
            links: u64::try_from(wide(stat.st_nlink)).unwrap_or(u64::MAX),
            id: (wide(stat.st_dev), wide(stat.st_ino)),
        }
    }

    impl PlainDir {
        pub(crate) fn root(path: &Path) -> io::Result<Self> {
            let path = path.canonicalize()?;
            let fd = rustix::fs::openat(CWD, &path, DIR | OFlags::NOFOLLOW, Mode::empty())?;
            Ok(Self { fd, path })
        }

        pub(crate) fn child(&self, name: &str, missing: Missing, links: Links) -> io::Result<Self> {
            let flags = match links {
                Links::Follow => DIR,
                Links::Refuse => DIR | OFlags::NOFOLLOW,
            };
            let open = || rustix::fs::openat(&self.fd, name, flags, Mode::empty());
            let fd = match open() {
                Err(rustix::io::Errno::NOENT) if missing == Missing::Create => {
                    match rustix::fs::mkdirat(&self.fd, name, Mode::from_raw_mode(0o777)) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => open()?,
                        Err(e) => return Err(e.into()),
                    }
                }
                opened => opened?,
            };
            let mut path = self.path.join(name);
            if links == Links::Follow {
                path = path.canonicalize()?;
            }
            Ok(Self { fd, path })
        }

        pub(crate) fn names(&self) -> io::Result<Vec<String>> {
            let mut names = Vec::new();
            for entry in rustix::fs::Dir::read_from(&self.fd)? {
                if let Ok(name) = entry?.file_name().to_str() {
                    names.push(name.to_owned());
                }
            }
            Ok(names)
        }

        pub(super) fn info(&self, name: &str) -> io::Result<Info> {
            let stat = rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
            Ok(info(&stat))
        }

        pub(super) fn open(&self, name: &str, how: Open) -> io::Result<File> {
            let flags = FILE
                | match how {
                    Open::Read => OFlags::RDONLY,
                    Open::Append => OFlags::RDWR | OFlags::APPEND,
                    Open::AppendOrCreate => OFlags::RDWR | OFlags::APPEND | OFlags::CREATE,
                };
            let fd = rustix::fs::openat(&self.fd, name, flags, PRIVATE)?;
            let info = info(&rustix::fs::fstat(&fd)?);
            if !info.regular || (how != Open::Read && !info.single()) {
                return Err(refused("not a plain file"));
            }
            Ok(File::from(fd))
        }

        pub(super) fn create_new(&self, name: &str) -> io::Result<File> {
            let flags = FILE | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
            Ok(File::from(rustix::fs::openat(
                &self.fd, name, flags, PRIVATE,
            )?))
        }

        pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            Ok(rustix::fs::renameat(&self.fd, from, &self.fd, to)?)
        }

        /// Gives a file of this folder the same name in `to`; an existing name is an error.
        pub(super) fn link(&self, name: &str, to: &Self) -> io::Result<()> {
            Ok(rustix::fs::linkat(
                &self.fd,
                name,
                &to.fd,
                name,
                AtFlags::empty(),
            )?)
        }

        pub(super) fn remove(&self, name: &str) -> io::Result<()> {
            Ok(rustix::fs::unlinkat(&self.fd, name, AtFlags::empty())?)
        }
    }
}

#[cfg(windows)]
mod os {
    use super::{Info, Links, Missing, Open, refused};
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    pub(crate) struct PlainDir {
        /// Shared for reading and writing only, so the folder cannot be renamed or removed.
        _held: File,
        pub(super) path: PathBuf,
    }

    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_SHARE_READ_WRITE: u32 = 0x3;
    /// `FILE_FLAG_BACKUP_SEMANTICS` opens folders, `FILE_FLAG_OPEN_REPARSE_POINT` a link itself.
    const NO_FOLLOW: u32 = 0x0200_0000 | 0x0020_0000;

    fn info(file: &File) -> io::Result<Info> {
        let about = winapi_util::file::information(file)?;
        Ok(Info {
            regular: file.metadata()?.is_file() && winapi_util::file::typ(file)?.is_disk(),
            links: about.number_of_links(),
            id: (
                about.volume_serial_number().into(),
                about.file_index().into(),
            ),
        })
    }

    impl PlainDir {
        fn hold(path: PathBuf) -> io::Result<Self> {
            let held = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ_WRITE)
                .custom_flags(NO_FOLLOW)
                .open(&path)?;
            // A junction is a link here.
            if held.metadata()?.is_dir() {
                Ok(Self { _held: held, path })
            } else {
                Err(refused("not a real folder"))
            }
        }

        pub(crate) fn root(path: &Path) -> io::Result<Self> {
            Self::hold(path.canonicalize()?)
        }

        pub(crate) fn child(&self, name: &str, missing: Missing, links: Links) -> io::Result<Self> {
            let path = self.path.join(name);
            if missing == Missing::Create
                && let Err(e) = fs::create_dir(&path)
                && e.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(e);
            }
            Self::hold(match links {
                Links::Follow => path.canonicalize()?,
                Links::Refuse => path,
            })
        }

        pub(crate) fn names(&self) -> io::Result<Vec<String>> {
            let mut names = Vec::new();
            for entry in fs::read_dir(&self.path)? {
                if let Ok(name) = entry?.file_name().into_string() {
                    names.push(name);
                }
            }
            Ok(names)
        }

        pub(super) fn info(&self, name: &str) -> io::Result<Info> {
            info(
                &OpenOptions::new()
                    .access_mode(FILE_READ_ATTRIBUTES)
                    .custom_flags(NO_FOLLOW)
                    .open(self.path.join(name))?,
            )
        }

        pub(super) fn open(&self, name: &str, how: Open) -> io::Result<File> {
            let path = self.path.join(name);
            let mut options = OpenOptions::new();
            options.read(true).append(how != Open::Read);
            // Looked at before, and again once open: the name must stand for the opened file itself.
            let file = match self.info(name) {
                Ok(before) if before.regular => options.open(&path)?,
                Ok(_) => return Err(refused("not a plain file")),
                Err(e) if e.kind() == io::ErrorKind::NotFound && how == Open::AppendOrCreate => {
                    options.create_new(true).open(&path)?
                }
                Err(e) => return Err(e),
            };
            let (opened, named) = (info(&file)?, self.info(name)?);
            if !opened.regular || opened.id != named.id || (how != Open::Read && !opened.single()) {
                return Err(refused("not a plain file"));
            }
            Ok(file)
        }

        pub(super) fn create_new(&self, name: &str) -> io::Result<File> {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.path.join(name))
        }

        pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            fs::rename(self.path.join(from), self.path.join(to))
        }

        /// Gives a file of this folder the same name in `to`; an existing name is an error.
        pub(super) fn link(&self, name: &str, to: &Self) -> io::Result<()> {
            fs::hard_link(self.path.join(name), to.path.join(name))
        }

        pub(super) fn remove(&self, name: &str) -> io::Result<()> {
            fs::remove_file(self.path.join(name))
        }
    }
}

pub(crate) use os::PlainDir;

/// Whether `name` is a single file name.
pub(crate) fn is_file_name(name: &str) -> bool {
    // On Windows a colon names a stream of another file.
    let stream = cfg!(windows) && name.contains(':');
    !(stream || matches!(name, "" | "." | "..") || name.contains(['/', '\\']))
}

/// At most [`READ_CAP`] bytes from the start of `file`; a longer one is an error.
pub(crate) fn read_whole(file: &mut File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // One byte over the cap, so a file that grows while it is read is refused too.
    file.take(READ_CAP + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > READ_CAP) {
        return Err(refused("file is too large"));
    }
    Ok(bytes)
}

/// Lossy UTF-8, as Node reads text.
pub(crate) fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

impl PlainDir {
    /// The folder's real path.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The path of `name` in it.
    pub(crate) fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The text and modification time of a file of at most [`READ_CAP`] bytes.
    pub(crate) fn read(&self, name: &str) -> io::Result<(String, SystemTime)> {
        let mut file = self.open(name, Open::Read)?;
        let modified = file.metadata()?.modified()?;
        Ok((text(read_whole(&mut file)?), modified))
    }

    /// The last [`READ_CAP`] bytes of a file, without a cut first line.
    pub(crate) fn read_tail(&self, name: &str) -> io::Result<String> {
        let mut file = self.open(name, Open::Read)?;
        // One byte before the window says whether the window starts on a line.
        let start = file.metadata()?.len().checked_sub(READ_CAP + 1);
        if let Some(start) = start {
            file.seek(SeekFrom::Start(start))?;
        }
        let mut bytes = Vec::new();
        file.take(READ_CAP + 1).read_to_end(&mut bytes)?;
        if start.is_some() {
            let cut = bytes
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |i| i + 1);
            bytes.drain(..cut);
        }
        Ok(text(bytes))
    }

    /// Opens a file to read it and write at its end.
    pub(crate) fn open_append(&self, name: &str) -> io::Result<File> {
        self.open(name, Open::Append)
    }

    /// Appends `data`, on a new line when the file does not end with one.
    pub(crate) fn append(&self, name: &str, data: &str, missing: Missing) -> io::Result<()> {
        let how = match missing {
            Missing::Create => Open::AppendOrCreate,
            Missing::Fail => Open::Append,
        };
        let mut file = self.open(name, how)?;
        let mut last = *b"\n";
        if file.metadata()?.len() > 0 {
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
        }
        if last == *b"\n" {
            file.write_all(data.as_bytes())
        } else {
            file.write_all(format!("\n{data}").as_bytes())
        }
    }

    /// Writes a file whole: a new file, private to the user, takes the name. A name that stands for anything but a
    /// plain file is left alone.
    pub(crate) fn write(&self, name: &str, data: &[u8]) -> io::Result<()> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        match self.info(name) {
            Ok(there) if !there.single() => return Err(refused("not a plain file")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let temp = format!(".{name}.{}.{nanos:x}.{count}.tmp", std::process::id());
        let mut file = self.create_new(&temp)?;
        let written = file.write_all(data).and_then(|()| file.sync_all());
        drop(file);
        written
            .and_then(|()| lucid_base::atomic_file::with_retry(|| self.rename(&temp, name)))
            .inspect_err(|_| {
                let _ = self.remove(&temp); // best effort
            })
    }

    /// Removes a regular file.
    pub(crate) fn delete(&self, name: &str) -> io::Result<()> {
        if self.info(name)?.regular {
            self.remove(name)
        } else {
            Err(refused("not a plain file"))
        }
    }

    /// Moves a file to `to` under the same name, never replacing one there (`AlreadyExists`).
    pub(crate) fn move_to(&self, name: &str, to: &Self) -> io::Result<()> {
        self.move_with(name, to, Self::link, File::write_all)
    }

    /// [`Self::move_to`] with an injectable `link` and `write`, so a test can stand in a file system without hard
    /// links or a full disk.
    fn move_with(
        &self,
        name: &str,
        to: &Self,
        link: impl FnOnce(&Self, &str, &Self) -> io::Result<()>,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.info(name)?.single() {
            return Err(refused("not a plain file"));
        }
        // A second name for the file cannot replace one; then the old name goes.
        match link(self, name, to) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
            Err(_) => self.copy_new(name, to, write)?,
            Ok(()) => {}
        }
        self.remove(name).inspect_err(|_| {
            let _ = to.remove(name); // back to where it was
        })
    }

    /// Copies bytes, mode and times into a new file, synced. A copy that fails is removed again.
    fn copy_new(
        &self,
        name: &str,
        to: &Self,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut source = self.open(name, Open::Read)?;
        let bytes = read_whole(&mut source)?;
        let about = source.metadata()?;
        let times = FileTimes::new()
            .set_accessed(about.accessed()?)
            .set_modified(about.modified()?);
        let mut copy = to.create_new(name)?;
        let copied = write(&mut copy, &bytes)
            .and_then(|()| copy.set_times(times))
            .and_then(|()| copy.set_permissions(about.permissions()))
            .and_then(|()| copy.sync_all());
        drop(copy);
        copied.inspect_err(|_| {
            let _ = to.remove(name); // this call created it
        })
    }

    /// Whether `name` is one file with exactly two names, here and in `other`: a move that stopped half way.
    pub(crate) fn shares(&self, name: &str, other: &Self) -> bool {
        matches!((self.info(name), other.info(name)), (Ok(a), Ok(b))
            if a.regular && b.regular && a.links == 2 && b.links == 2 && a.id == b.id)
    }
}

#[cfg(test)]
mod tests {
    use super::{Links, Missing, PlainDir};
    use std::fs::{self, File};
    use std::io::{self, ErrorKind, Write};
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    struct Shelves {
        base: PathBuf,
        active: PlainDir,
        archived: PlainDir,
    }

    impl Shelves {
        fn new(name: &str) -> Self {
            let base =
                std::env::temp_dir().join(format!("lucid-plain-dir-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(&base).expect("base");
            let root = PlainDir::root(&base).expect("root");
            let child = |name| {
                root.child(name, Missing::Create, Links::Refuse)
                    .expect("folder")
            };
            Self {
                active: child("active"),
                archived: child("archived"),
                base,
            }
        }
    }

    impl Drop for Shelves {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    const NAME: &str = "aaa-a.report.md";

    fn no_links(_: &PlainDir, _: &str, _: &PlainDir) -> io::Result<()> {
        Err(io::Error::from(ErrorKind::PermissionDenied))
    }

    fn full_disk(file: &mut File, bytes: &[u8]) -> io::Result<()> {
        file.write_all(&bytes[..65536])?;
        Err(io::Error::from(ErrorKind::StorageFull))
    }

    fn write(file: &mut File, bytes: &[u8]) -> io::Result<()> {
        file.write_all(bytes)
    }

    #[test]
    fn a_copy_that_stops_part_way_keeps_the_source_and_can_be_retried() {
        let s = Shelves::new("part");
        let body = format!("# After-Action Report: A\n{}", "y".repeat(200_000));
        fs::write(s.active.join(NAME), &body).expect("report");
        let stopped = s.active.move_with(NAME, &s.archived, no_links, full_disk);
        assert!(stopped.is_err());
        assert_eq!(fs::read_to_string(s.active.join(NAME)).expect("kept"), body);
        assert!(!s.archived.join(NAME).exists());
        s.active
            .move_with(NAME, &s.archived, no_links, write)
            .expect("retried");
        let moved = fs::read_to_string(s.archived.join(NAME)).expect("moved");
        assert_eq!(moved, body);
        assert!(!s.active.join(NAME).exists());
    }

    #[test]
    fn a_refused_copy_leaves_the_file_on_the_other_shelf_alone() {
        let s = Shelves::new("taken");
        fs::write(s.active.join(NAME), "active").expect("active");
        fs::write(s.archived.join(NAME), "archived").expect("archived");
        let taken = s.active.move_with(NAME, &s.archived, no_links, write);
        assert_eq!(taken.expect_err("taken").kind(), ErrorKind::AlreadyExists);
        let read = |dir: &PlainDir| fs::read_to_string(dir.join(NAME)).expect("read");
        assert_eq!(
            (read(&s.active), read(&s.archived)),
            ("active".into(), "archived".into())
        );
    }

    #[test]
    fn a_copy_keeps_the_bytes_mode_and_modified_time_and_has_the_size_cap() {
        let s = Shelves::new("same");
        let bytes = b"# After-Action Report: A\n\xff\xfe\x80";
        let source = s.active.join(NAME);
        fs::write(&source, bytes).expect("report");
        let then = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        File::options()
            .write(true)
            .open(&source)
            .and_then(|f| f.set_modified(then))
            .expect("time");
        #[cfg(unix)]
        fs::set_permissions(&source, std::os::unix::fs::PermissionsExt::from_mode(0o640))
            .expect("mode");
        s.active
            .move_with(NAME, &s.archived, no_links, write)
            .expect("moved");
        let moved = s.archived.join(NAME);
        assert_eq!(fs::read(&moved).expect("bytes"), bytes);
        let about = fs::metadata(&moved).expect("stat");
        assert_eq!(about.modified().expect("time"), then);
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o777,
            0o640
        );

        let big = File::create(&source).expect("big");
        big.set_len(super::READ_CAP + 1).expect("size");
        let refused = s.active.move_with(NAME, &s.archived, no_links, write);
        assert!(refused.is_err());
        assert!(source.exists());
    }
}
