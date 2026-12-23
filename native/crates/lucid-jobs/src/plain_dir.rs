// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A real folder held open, and the plain files directly in it: the file rules of `desktop/goal_memory.ts`
//! (ADR-0845). A folder or file that is a link is refused, a file must be regular, and one opened to append or about
//! to be replaced must have a single name.
//!
//! The folder is found once, and every call then goes through its descriptor or handle (`openat` and its relatives,
//! `NtCreateFile` with a root directory). A path that changes meanwhile leads nowhere else.
//!
//! A move never replaces a file and never leaves it without a name. On Unix it is one rename; where the system has no
//! rename that spares an existing file, and on Windows, a copy gets the new name and the old one goes only once the copy
//! is complete.

use lucid_base::atomic_file::with_retry;
use std::fs::{File, FileTimes, Metadata};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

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
    /// When the file, its names included, last changed.
    changed: SystemTime,
}

impl Info {
    /// A regular file with one name.
    fn single(&self) -> bool {
        self.regular && self.links == 1
    }

    /// The same file under exactly two names: a move made of link and unlink that has not removed the old one.
    fn half_moved(&self, other: &Self) -> bool {
        self.regular && self.links == 2 && other.links == 2 && self.id == other.id
    }

    /// Nothing changed the file for `quiet`. A clock that went back says no.
    fn quiet_for(&self, quiet: Duration) -> bool {
        SystemTime::now()
            .duration_since(self.changed)
            .is_ok_and(|age| age >= quiet)
    }
}

/// One change of the reports at a time: among threads always, among processes where the system can.
pub(crate) struct Lock {
    _threads: MutexGuard<'static, ()>,
    processes: bool,
}

fn moving() -> io::Error {
    refused("another move of this file is not finished")
}

/// There is no move in one call between these folders.
fn unsupported(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::CrossesDevices
    )
}

/// A name of this process alone, for a file that is not finished.
fn temp_name(stem: &str) -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!(".{stem}.{}.{nanos:x}.{count}.tmp", std::process::id())
}

#[cfg(unix)]
mod os {
    use super::{Info, Links, Missing, Open, moving, refused};
    use rustix::fs::{AtFlags, CWD, FileType, FlockOperation, Mode, OFlags, RenameFlags};
    use rustix::io::Errno;
    use std::fs::File;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, UNIX_EPOCH};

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
    /// How long another process may hold the folder's lock.
    const LOCK_WAIT: Duration = Duration::from_secs(1);

    pub(super) fn info_of(file: &File) -> io::Result<Info> {
        Ok(info(&rustix::fs::fstat(file)?))
    }

    fn info(stat: &rustix::fs::Stat) -> Info {
        // The field types differ between systems.
        fn wide(n: impl Into<i128>) -> i128 {
            n.into()
        }
        Info {
            regular: FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile,
            links: u64::try_from(wide(stat.st_nlink)).unwrap_or(u64::MAX),
            id: (wide(stat.st_dev), wide(stat.st_ino)),
            changed: UNIX_EPOCH
                + Duration::new(
                    u64::try_from(wide(stat.st_ctime)).unwrap_or(0),
                    u32::try_from(wide(stat.st_ctime_nsec)).unwrap_or(0),
                ),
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
                Err(Errno::NOENT) if missing == Missing::Create => {
                    match rustix::fs::mkdirat(&self.fd, name, Mode::from_raw_mode(0o777)) {
                        Ok(()) | Err(Errno::EXIST) => open()?,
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
            let mut tries = 0;
            let fd = loop {
                match rustix::fs::openat(&self.fd, name, flags, PRIVATE) {
                    // macOS says so when another process makes the file at the same time.
                    Err(Errno::NOENT) if how == Open::AppendOrCreate && tries < 100 => tries += 1,
                    opened => break opened?,
                }
            };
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

        /// Moves a file to the same name in `to` in one step; an existing name is an error, and `Unsupported` is a
        /// file system without that call.
        pub(super) fn rename_new(&self, name: &str, to: &Self) -> io::Result<()> {
            match rustix::fs::renameat_with(&self.fd, name, &to.fd, name, RenameFlags::NOREPLACE) {
                Err(e)
                    if [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP]
                        .contains(&e) =>
                {
                    Err(io::ErrorKind::Unsupported.into())
                }
                moved => Ok(moved?),
            }
        }

        /// Takes the folder's lock, held until the folder is closed. `false`: another program keeps it, or the file
        /// system has none.
        pub(super) fn lock_processes(&self) -> bool {
            let until = Instant::now() + LOCK_WAIT;
            loop {
                match rustix::fs::flock(&self.fd, FlockOperation::NonBlockingLockExclusive) {
                    Ok(()) => return true,
                    Err(Errno::WOULDBLOCK | Errno::INTR) if Instant::now() < until => {
                        std::thread::sleep(Duration::from_micros(200));
                    }
                    Err(_) => return false,
                }
            }
        }

        /// Removes `name` while it is the second name of a file `other` has too. The caller holds the lock.
        pub(super) fn remove_second(
            &self,
            name: &str,
            other: &Self,
            quiet: Duration,
        ) -> io::Result<()> {
            let here = self.info(name)?;
            if !here.half_moved(&other.info(name)?) || !here.quiet_for(quiet) {
                return Err(moving());
            }
            self.remove(name)
        }

        pub(super) fn remove(&self, name: &str) -> io::Result<()> {
            Ok(rustix::fs::unlinkat(&self.fd, name, AtFlags::empty())?)
        }
    }
}

#[cfg(windows)]
mod os {
    use super::{Info, Links, Missing, Open, finish_copy, moving, refused, temp_name};
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::time::{Duration, SystemTime};
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_CREATE, FILE_DIRECTORY_FILE, FILE_DISPOSITION_DELETE,
        FILE_DISPOSITION_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_INFORMATION_EX,
        FILE_DISPOSITION_POSIX_SEMANTICS, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_IF,
        FILE_OPEN_REPARSE_POINT, FILE_RENAME_IGNORE_READONLY_ATTRIBUTE,
        FILE_RENAME_POSIX_SEMANTICS, FILE_RENAME_REPLACE_IF_EXISTS, FILE_SYNCHRONOUS_IO_NONALERT,
        FileDispositionInformation, FileDispositionInformationEx, FileRenameInformation,
        FileRenameInformationEx, NtCreateFile, NtSetInformationFile,
    };
    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, HANDLE, NTSTATUS,
        OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA, FileBasicInfo,
        GetFileInformationByHandleEx, SYNCHRONIZE,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    pub(crate) struct PlainDir {
        /// Shared for reading and writing only, so the folder cannot be renamed or removed.
        pub(super) held: File,
        pub(super) path: PathBuf,
    }

    /// How a folder is shared while it is held.
    const HELD: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;
    const SHARED: u32 = HELD | FILE_SHARE_DELETE;
    /// The longest file name, in UTF-16 units.
    const NAME_UNITS: usize = 255;

    /// `FILE_RENAME_INFORMATION` with room for the name.
    #[repr(C)]
    struct Rename {
        flags: u32,
        root: HANDLE,
        name_bytes: u32,
        name: [u16; NAME_UNITS],
    }

    fn check(status: NTSTATUS) -> io::Result<()> {
        if status >= 0 {
            return Ok(());
        }
        // SAFETY: takes a number and returns one.
        let code = unsafe { RtlNtStatusToDosError(status) };
        Err(io::Error::from_raw_os_error(code.cast_signed()))
    }

    fn size_of<T>() -> u32 {
        u32::try_from(std::mem::size_of::<T>()).expect("a small structure")
    }

    /// The UTF-16 units of one file name, and their length in bytes.
    fn wide(name: &str) -> io::Result<(Vec<u16>, u16)> {
        let units: Vec<u16> = name.encode_utf16().collect();
        match u16::try_from(units.len() * 2) {
            Ok(bytes) if (1..=NAME_UNITS).contains(&units.len()) && !units.contains(&0) => {
                Ok((units, bytes))
            }
            _ => Err(refused("not a file name")),
        }
    }

    /// Opens `name` in the folder `dir` itself. A link on the way, `name` included, is an error, or with
    /// `FILE_OPEN_REPARSE_POINT` opened as the link it is.
    fn open_at(
        dir: &File,
        name: &str,
        access: u32,
        share: u32,
        disposition: u32,
        options: u32,
    ) -> io::Result<File> {
        let (mut units, bytes) = wide(name)?;
        let object_name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: units.as_mut_ptr(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>(),
            RootDirectory: dir.as_raw_handle(),
            ObjectName: &raw const object_name,
            Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            SecurityDescriptor: ptr::null(),
            SecurityQualityOfService: ptr::null(),
        };
        let mut handle: HANDLE = ptr::null_mut();
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: every pointer is to a local that lives through the call, the name's buffer (`units`) and the
        // folder's handle included; the optional ones are null with length 0.
        check(unsafe {
            NtCreateFile(
                &raw mut handle,
                access | SYNCHRONIZE,
                &raw const attributes,
                &raw mut status,
                ptr::null(),
                FILE_ATTRIBUTE_NORMAL,
                share,
                disposition,
                options | FILE_SYNCHRONOUS_IO_NONALERT,
                ptr::null(),
                0,
            )
        })?;
        // SAFETY: the call succeeded, so the handle is open, and nothing else owns it.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    fn set<T>(file: &File, class: i32, value: &T) -> io::Result<()> {
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: the handle is open, and `value` is a structure of the class with its own size.
        check(unsafe {
            NtSetInformationFile(
                file.as_raw_handle(),
                &raw mut status,
                ptr::from_ref(value).cast(),
                size_of::<T>(),
                class,
            )
        })
    }

    /// The file system does not know the call.
    fn unknown(e: &io::Error) -> bool {
        let codes = [
            ERROR_INVALID_FUNCTION,
            ERROR_INVALID_PARAMETER,
            ERROR_NOT_SUPPORTED,
        ];
        e.raw_os_error()
            .is_some_and(|c| codes.contains(&c.cast_unsigned()))
    }

    /// `newer`, or `older` where the file system does not know it.
    fn either(newer: io::Result<()>, older: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        match newer {
            Err(e) if unknown(&e) => older(),
            done => done,
        }
    }

    /// Removes the name `file` was opened by.
    fn dispose(file: &File) -> io::Result<()> {
        let flags = FILE_DISPOSITION_DELETE
            | FILE_DISPOSITION_POSIX_SEMANTICS
            | FILE_DISPOSITION_IGNORE_READONLY_ATTRIBUTE;
        let newer = FILE_DISPOSITION_INFORMATION_EX { Flags: flags };
        either(set(file, FileDispositionInformationEx, &newer), || {
            set(file, FileDispositionInformation, &1_u8)
        })
    }

    pub(super) fn info_of(file: &File) -> io::Result<Info> {
        let about = winapi_util::file::information(file)?;
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: the handle is open, and the buffer is the structure of this class with its own size.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // 100 ns steps since 1601.
        let since_1970 = u64::try_from(basic.ChangeTime)
            .unwrap_or(0)
            .saturating_sub(116_444_736_000_000_000);
        Ok(Info {
            regular: file.metadata()?.is_file() && winapi_util::file::typ(file)?.is_disk(),
            links: about.number_of_links(),
            id: (
                about.volume_serial_number().into(),
                about.file_index().into(),
            ),
            changed: SystemTime::UNIX_EPOCH
                + Duration::from_micros(since_1970 / 10)
                + Duration::from_nanos(since_1970 % 10 * 100),
        })
    }

    impl PlainDir {
        fn hold(path: PathBuf) -> io::Result<Self> {
            let held = OpenOptions::new()
                .read(true)
                .share_mode(HELD)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            let dir = Self { held, path };
            dir.real()?;
            Ok(dir)
        }

        /// The held folder is no link. A junction is one, and an empty folder can be turned into one while it is held.
        fn real(&self) -> io::Result<()> {
            if self.held.metadata()?.is_dir() {
                Ok(())
            } else {
                Err(refused("not a real folder"))
            }
        }

        pub(crate) fn root(path: &Path) -> io::Result<Self> {
            // Some RAM and virtual drives cannot name the final path; a link is then refused.
            Self::hold(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()))
        }

        pub(crate) fn child(&self, name: &str, missing: Missing, links: Links) -> io::Result<Self> {
            let path = self.path.join(name);
            if links == Links::Follow {
                if missing == Missing::Create
                    && let Err(e) = fs::create_dir(&path)
                    && e.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(e);
                }
                return Self::root(&path);
            }
            let disposition = match missing {
                Missing::Create => FILE_OPEN_IF,
                Missing::Fail => FILE_OPEN,
            };
            let options = FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT;
            let held = open_at(
                &self.held,
                name,
                FILE_GENERIC_READ,
                HELD,
                disposition,
                options,
            )?;
            let dir = Self { held, path };
            dir.real()?;
            Ok(dir)
        }

        /// Read by path: a name is only ever opened in the held folder.
        pub(crate) fn names(&self) -> io::Result<Vec<String>> {
            let mut names = Vec::new();
            for entry in fs::read_dir(&self.path)? {
                if let Ok(name) = entry?.file_name().into_string() {
                    names.push(name);
                }
            }
            Ok(names)
        }

        /// The name itself, a link not followed.
        fn entry(&self, name: &str, access: u32, share: u32) -> io::Result<File> {
            let access = access | FILE_READ_ATTRIBUTES;
            open_at(
                &self.held,
                name,
                access,
                share,
                FILE_OPEN,
                FILE_OPEN_REPARSE_POINT,
            )
        }

        /// Opens a file without sharing deletion: until it is closed, no one removes, moves or replaces this name of
        /// it. That holds for the name only: NTFS counts who shares deletion per name (`IoCheckLinkShareAccess`), so a
        /// second name can go meanwhile. Some network drives count per file.
        pub(super) fn keep(&self, name: &str) -> io::Result<File> {
            open_at(
                &self.held,
                name,
                FILE_GENERIC_READ | DELETE,
                HELD,
                FILE_OPEN,
                FILE_NON_DIRECTORY_FILE,
            )
        }

        /// Opens a file by its name here and by its name in `other`, so that neither goes. An error on a drive that
        /// counts per file.
        pub(super) fn keep_both(&self, name: &str, other: &Self) -> io::Result<(File, File)> {
            Ok((self.keep(name)?, other.keep(name)?))
        }

        pub(super) fn info(&self, name: &str) -> io::Result<Info> {
            info_of(&self.entry(name, 0, SHARED)?)
        }

        pub(super) fn open(&self, name: &str, how: Open) -> io::Result<File> {
            // Without the right to write data every write goes to the end.
            let append = FILE_GENERIC_READ | (FILE_GENERIC_WRITE & !FILE_WRITE_DATA);
            let (access, disposition) = match how {
                Open::Read => (FILE_GENERIC_READ, FILE_OPEN),
                Open::Append => (append, FILE_OPEN),
                Open::AppendOrCreate => (append, FILE_OPEN_IF),
            };
            let file = open_at(
                &self.held,
                name,
                access,
                SHARED,
                disposition,
                FILE_NON_DIRECTORY_FILE,
            )?;
            let info = info_of(&file)?;
            if !info.regular || (how != Open::Read && !info.single()) {
                return Err(refused("not a plain file"));
            }
            Ok(file)
        }

        pub(super) fn create_new(&self, name: &str) -> io::Result<File> {
            let access = FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES;
            open_at(
                &self.held,
                name,
                access,
                SHARED,
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE,
            )
        }

        fn rename_to(&self, file: &File, name: &str, class: i32, flags: u32) -> io::Result<()> {
            let (units, bytes) = wide(name)?;
            let mut rename = Rename {
                flags,
                root: self.held.as_raw_handle(),
                name_bytes: bytes.into(),
                name: [0; NAME_UNITS],
            };
            rename.name[..units.len()].copy_from_slice(&units);
            set(file, class, &rename)
        }

        pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            // The open file keeps the folder from being empty, so from being turned into a link.
            let file = self.entry(from, DELETE, SHARED)?;
            self.real()?;
            let flags = FILE_RENAME_REPLACE_IF_EXISTS
                | FILE_RENAME_POSIX_SEMANTICS
                | FILE_RENAME_IGNORE_READONLY_ATTRIBUTE;
            either(
                self.rename_to(&file, to, FileRenameInformationEx, flags),
                || {
                    self.rename_to(
                        &file,
                        to,
                        FileRenameInformation,
                        FILE_RENAME_REPLACE_IF_EXISTS,
                    )
                },
            )
        }

        /// Moves a file to the same name in `to`; an existing name is an error.
        ///
        /// A Windows rename takes a second name of the same file for no obstacle and joins the two, also without
        /// replacing, so it cannot run beside a store that moves with link and unlink. Here a whole copy takes the
        /// new name in one step and then the old file goes. The old name is kept meanwhile, so no other process
        /// removes or replaces it: until this call removes it, the report has that name.
        pub(super) fn rename_new(&self, name: &str, to: &Self) -> io::Result<()> {
            let mut source = self.keep(name)?;
            if !info_of(&source)?.single() {
                return Err(refused("not a plain file"));
            }
            let access = FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES | DELETE;
            let temp = temp_name("move");
            let mut copy = open_at(
                &to.held,
                &temp,
                access,
                HELD,
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE,
            )?;
            let about = source.metadata()?;
            let moved = io::copy(&mut source, &mut copy)
                .and_then(|_| finish_copy(&copy, &about))
                // The copy keeps the folder from being empty, so from being turned into a link.
                .and_then(|()| to.real())
                .and_then(|()| to.rename_to(&copy, name, FileRenameInformation, 0))
                .and_then(|()| {
                    let now = source.metadata()?;
                    if now.len() == about.len() && now.modified()? == about.modified()? {
                        dispose(&source)
                    } else {
                        Err(refused("the file changed while it was moved"))
                    }
                });
            if moved.is_err() {
                // The old file is still held, so this is never the last one.
                let _ = dispose(&copy);
            }
            moved
        }

        /// `remove_second` shuts other processes out by itself.
        #[expect(clippy::unused_self, reason = "the Unix version locks the folder")]
        pub(super) fn lock_processes(&self) -> bool {
            true
        }

        /// Removes `name` while it is the second name of a file `other` has too. Both names are kept until then, so
        /// the one in `other` is still there when this one goes.
        pub(super) fn remove_second(
            &self,
            name: &str,
            other: &Self,
            quiet: Duration,
        ) -> io::Result<()> {
            let (file, kept) = self.keep_both(name, other)?;
            let here = info_of(&file)?;
            if !here.half_moved(&info_of(&kept)?) || !here.quiet_for(quiet) {
                return Err(moving());
            }
            dispose(&file)
        }

        pub(super) fn remove(&self, name: &str) -> io::Result<()> {
            dispose(&self.entry(name, DELETE, SHARED)?)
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

/// Gives a copy the times and mode of the file it was made from, and syncs it.
fn finish_copy(copy: &File, about: &Metadata) -> io::Result<()> {
    let times = FileTimes::new()
        .set_accessed(about.accessed()?)
        .set_modified(about.modified()?);
    copy.set_times(times)?;
    copy.set_permissions(about.permissions())?;
    copy.sync_all()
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
        match self.info(name) {
            Ok(there) if !there.single() => return Err(refused("not a plain file")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let temp = temp_name(name);
        let mut file = self.create_new(&temp)?;
        let written = file.write_all(data).and_then(|()| file.sync_all());
        drop(file);
        written
            .and_then(|()| with_retry(|| self.rename(&temp, name)))
            .inspect_err(|_| {
                let _ = self.remove(&temp); // best effort
            })
    }

    /// Removes a regular file.
    pub(crate) fn delete(&self, name: &str) -> io::Result<()> {
        if self.info(name)?.regular {
            with_retry(|| self.remove(name))
        } else {
            Err(refused("not a plain file"))
        }
    }

    /// Waits for the other threads, and up to a second for other processes. The lock ends with this folder.
    pub(crate) fn lock(&self) -> Lock {
        static CHANGES: Mutex<()> = Mutex::new(());
        Lock {
            _threads: CHANGES.lock().unwrap_or_else(PoisonError::into_inner),
            processes: self.lock_processes(),
        }
    }

    /// Moves a file to `to` under the same name, never replacing one there (`AlreadyExists`).
    pub(crate) fn move_to(&self, name: &str, to: &Self, _lock: &Lock) -> io::Result<()> {
        self.move_with(name, to, Self::rename_new, File::write_all)
    }

    /// [`Self::move_to`] with an injectable `rename_new` and `write`, so a test can stand in a file system without
    /// such a call or a full disk.
    fn move_with(
        &self,
        name: &str,
        to: &Self,
        rename_new: impl Fn(&Self, &str, &Self) -> io::Result<()>,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.info(name)?.single() {
            return Err(refused("not a plain file"));
        }
        match with_retry(|| rename_new(self, name, to)) {
            Err(e) if unsupported(&e) && self.cannot_rename_to(to, &rename_new) => {}
            done => return done,
        }
        // A copy, not a second name: a store that takes two names for a stopped move would remove one of them.
        let copied = self.copy_new(name, to, write)?;
        // From here on both files stay unless the old one is still what was copied.
        let removed = match self.info(name) {
            Ok(now) if now.id == copied.id && now.changed == copied.changed => {
                with_retry(|| self.remove(name))
            }
            Ok(_) => Err(refused("the file changed while it was moved")),
            Err(e) => Err(e),
        };
        match removed {
            // Someone else removed the old name; the copy is the file.
            Err(e) if e.kind() == io::ErrorKind::NotFound && to.info(name).is_ok() => Ok(()),
            done => done,
        }
    }

    /// Asks again with a file no one else moves: a system can say `Unsupported` of a file that is moved twice at once.
    fn cannot_rename_to(
        &self,
        to: &Self,
        rename_new: impl Fn(&Self, &str, &Self) -> io::Result<()>,
    ) -> bool {
        let probe = temp_name("move");
        if self.create_new(&probe).is_err() {
            return false;
        }
        let renamed = rename_new(self, &probe, to);
        let _ = if renamed.is_ok() { to } else { self }.remove(&probe);
        renamed.is_err_and(|e| unsupported(&e))
    }

    /// Copies bytes, mode and times into a new file, synced, and returns what was copied. A copy that fails is
    /// removed again.
    fn copy_new(
        &self,
        name: &str,
        to: &Self,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> io::Result<Info> {
        let mut source = self.open(name, Open::Read)?;
        let info = os::info_of(&source)?;
        let bytes = read_whole(&mut source)?;
        let about = source.metadata()?;
        let mut copy = to.create_new(name)?;
        let ours = os::info_of(&copy).map(|i| i.id);
        let copied = write(&mut copy, &bytes).and_then(|()| finish_copy(&copy, &about));
        drop(copy);
        if let Err(e) = copied {
            // Only the file this call made.
            if let (Ok(ours), Ok(there)) = (ours, to.info(name))
                && there.id == ours
            {
                let _ = to.remove(name);
            }
            return Err(e);
        }
        Ok(info)
    }

    /// Whether `name` is one file with exactly two names, here and in `other`: a move that is under way, or that
    /// stopped half way.
    pub(crate) fn shares(&self, name: &str, other: &Self) -> bool {
        self.info(name).is_ok_and(|here| {
            here.links == 2 && other.info(name).is_ok_and(|there| here.half_moved(&there))
        })
    }

    /// Finishes a move that stopped half way: `other` keeps the file, the name here goes. `false` when there is none.
    ///
    /// # Errors
    ///
    /// The move may still be under way: the file changed less than `quiet` ago, or other processes are not locked out.
    pub(crate) fn finish_move(
        &self,
        name: &str,
        other: &Self,
        lock: &Lock,
        quiet: Duration,
    ) -> io::Result<bool> {
        if !self.shares(name, other) {
            return Ok(false);
        }
        if !lock.processes {
            return Err(moving());
        }
        with_retry(|| self.remove_second(name, other, quiet))?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{Links, Missing, PlainDir};
    use std::fs::{self, File};
    use std::io::{self, ErrorKind, Write};
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    /// The held folders close before `base` removes them: Windows keeps a folder that is open.
    struct Shelves {
        active: PlainDir,
        archived: PlainDir,
        base: Base,
    }

    struct Base(PathBuf);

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
                base: Base(base),
            }
        }
    }

    impl Drop for Base {
        fn drop(&mut self) {
            let gone = fs::remove_dir_all(&self.0);
            assert!(gone.is_ok() || std::thread::panicking(), "{gone:?}");
        }
    }

    const NAME: &str = "aaa-a.report.md";

    fn no_rename(_: &PlainDir, _: &str, _: &PlainDir) -> io::Result<()> {
        Err(io::Error::from(ErrorKind::Unsupported))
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
        let stopped = s.active.move_with(NAME, &s.archived, no_rename, full_disk);
        assert!(stopped.is_err());
        assert_eq!(fs::read_to_string(s.active.join(NAME)).expect("kept"), body);
        assert!(!s.archived.join(NAME).exists());
        s.active
            .move_with(NAME, &s.archived, no_rename, write)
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
        let taken = s.active.move_with(NAME, &s.archived, no_rename, write);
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
            .move_with(NAME, &s.archived, no_rename, write)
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
        let refused = s.active.move_with(NAME, &s.archived, no_rename, write);
        assert!(refused.is_err());
        assert!(source.exists());
    }

    #[test]
    fn a_copy_whose_source_changed_or_went_away_removes_nothing() {
        let s = Shelves::new("changed");
        let (here, there) = (s.active.join(NAME), s.archived.join(NAME));
        // Another program saves the report again while it is copied, as a new file or into the same one.
        for in_place in [false, true] {
            let _ = fs::remove_file(&there);
            fs::write(&here, "old").expect("report");
            let moved = s
                .active
                .move_with(NAME, &s.archived, no_rename, |file, bytes| {
                    std::thread::sleep(Duration::from_millis(30));
                    if in_place {
                        fs::write(&here, "new")?;
                    } else {
                        fs::write(s.base.0.join("new"), "new")?;
                        fs::rename(s.base.0.join("new"), &here)?;
                    }
                    file.write_all(bytes)
                });
            assert!(moved.is_err(), "in place: {in_place}");
            assert_eq!(fs::read_to_string(&here).expect("saved again"), "new");
            assert_eq!(fs::read_to_string(&there).expect("copy"), "old");
        }
        // Another program removes the old name: the copy is the last one and stays.
        fs::remove_file(&there).expect("again");
        let gone = s
            .active
            .move_with(NAME, &s.archived, no_rename, |file, bytes| {
                fs::remove_file(&here)?;
                file.write_all(bytes)
            });
        gone.expect("moved");
        assert_eq!(fs::read_to_string(&there).expect("last"), "new");
    }

    #[test]
    fn a_failed_copy_removes_only_the_file_it_made() {
        let s = Shelves::new("mine");
        let (here, there) = (s.active.join(NAME), s.archived.join(NAME));
        fs::write(&here, "report").expect("report");
        // Another program moves the report over the copy, and then the disk is full.
        let failed = s.active.move_with(NAME, &s.archived, no_rename, |_, _| {
            fs::rename(&here, &there)?;
            Err(io::Error::from(ErrorKind::StorageFull))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_to_string(&there).expect("kept"), "report");
    }

    #[test]
    fn two_threads_that_can_only_copy_lose_nothing() {
        let s = Shelves::new("copies");
        fs::write(s.active.join(NAME), "report").expect("report");
        let folders = || {
            let root = PlainDir::root(&s.base.0).expect("root");
            let child = |name| {
                root.child(name, Missing::Fail, Links::Refuse)
                    .expect("folder")
            };
            (child("active"), child("archived"))
        };
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    for round in 0..1000 {
                        let (active, archived) = folders();
                        let _lock = active.lock();
                        // One of the two threads finds the report gone already.
                        let _ = if round % 2 == 0 {
                            active.move_with(NAME, &archived, no_rename, write)
                        } else {
                            archived.move_with(NAME, &active, no_rename, write)
                        };
                    }
                });
            }
        });
        let read = |dir: &PlainDir| fs::read_to_string(dir.join(NAME)).ok();
        let kept: Vec<_> = [read(&s.active), read(&s.archived)]
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(kept, ["report"]);
    }

    #[test]
    fn a_folder_in_the_way_of_a_move_is_left_alone() {
        let s = Shelves::new("folder");
        fs::write(s.active.join(NAME), "report").expect("report");
        fs::create_dir(s.archived.join(NAME)).expect("folder");
        let lock = s.active.lock();
        let taken = s.active.move_to(NAME, &s.archived, &lock);
        assert_eq!(taken.expect_err("taken").kind(), ErrorKind::AlreadyExists);
        assert!(s.active.join(NAME).exists());
        assert!(s.archived.join(NAME).is_dir());
    }

    #[test]
    fn a_second_name_of_the_file_itself_is_in_the_way_of_a_move() {
        let s = Shelves::new("itself");
        fs::write(s.active.join(NAME), "report").expect("report");
        fs::hard_link(s.active.join(NAME), s.archived.join(NAME)).expect("link");
        for (from, to) in [(&s.active, &s.archived), (&s.archived, &s.active)] {
            assert!(from.rename_new(NAME, to).is_err());
            assert!(s.active.shares(NAME, &s.archived), "both names stay");
        }
    }

    #[test]
    fn a_second_name_counts_as_a_change() {
        let s = Shelves::new("second");
        fs::write(s.active.join(NAME), "report").expect("report");
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            s.active
                .info(NAME)
                .expect("info")
                .quiet_for(Duration::from_millis(250))
        );
        fs::hard_link(s.active.join(NAME), s.archived.join(NAME)).expect("link");
        let info = s.active.info(NAME).expect("info");
        assert!(!info.quiet_for(Duration::from_millis(250)));
        assert!(s.active.shares(NAME, &s.archived));
    }

    /// The held folder turns into a junction, which Windows allows while it is empty.
    #[cfg(windows)]
    mod junction {
        use super::{NAME, Shelves};
        use crate::plain_dir::{Missing, PlainDir};
        use std::fs::{self, File};
        use std::io;
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use std::path::Path;
        use std::ptr;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        use windows_sys::Win32::System::IO::DeviceIoControl;
        use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;

        fn into_junction(folder: &Path, target: &Path) -> io::Result<()> {
            let target = target.to_str().expect("text");
            let target = format!(r"\??\{}", target.trim_start_matches(r"\\?\"));
            let name: Vec<u16> = target.encode_utf16().collect();
            let bytes = u16::try_from(name.len() * 2).expect("short");
            // Tag (IO_REPARSE_TAG_MOUNT_POINT), length, reserved; then the offsets and lengths of both names.
            let mut data: Vec<u16> = vec![0x0003, 0xA000, bytes + 12, 0, 0, bytes, bytes + 2, 0];
            data.extend(name);
            data.extend([0, 0]);
            let folder = File::options()
                .write(true)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(folder)?;
            let mut returned = 0;
            // SAFETY: the handle is open and `data` holds the length passed; there is no output or overlapped call.
            let ok = unsafe {
                DeviceIoControl(
                    folder.as_raw_handle(),
                    FSCTL_SET_REPARSE_POINT,
                    data.as_ptr().cast(),
                    u32::try_from(data.len() * 2).expect("short"),
                    ptr::null_mut(),
                    0,
                    &raw mut returned,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        #[test]
        fn a_held_folder_that_becomes_a_junction_leads_nowhere_else() {
            type Call = fn(&PlainDir, &PlainDir) -> io::Result<()>;
            let calls: [(&str, Call); 7] = [
                ("write", |_, to| to.write(NAME, b"x")),
                ("append", |_, to| to.append("log", "x", Missing::Create)),
                ("move", |from, to| from.move_to(NAME, to, &from.lock())),
                ("move back", |from, to| {
                    to.move_to("out.md", from, &from.lock())
                }),
                ("read", |_, to| to.read("out.md").map(drop)),
                ("append to", |_, to| to.append("out.md", "x", Missing::Fail)),
                ("delete", |_, to| to.delete("out.md")),
            ];
            for (what, call) in calls {
                let s = Shelves::new(&format!("junction-{}", what.replace(' ', "-")));
                let out = s.base.0.join("out");
                fs::create_dir(&out).expect("outside");
                fs::write(out.join("out.md"), "outside").expect("outside file");
                fs::write(s.active.join(NAME), "report").expect("report");
                into_junction(s.archived.path(), &out).expect("junction");
                assert!(
                    s.archived.path().join("out.md").exists(),
                    "the path leads outside"
                );
                let done = call(&s.active, &s.archived);
                let names: Vec<_> = fs::read_dir(&out)
                    .expect("outside")
                    .map(|e| e.expect("entry").file_name())
                    .collect();
                assert_eq!(names, ["out.md"], "{what}: {done:?}");
                let text = fs::read_to_string(out.join("out.md")).expect("outside file");
                assert_eq!(text, "outside", "{what}: {done:?}");
                assert!(done.is_err(), "{what}");
            }
        }

        /// Every way another program takes a name from a file: removing it, moving it, and moving a file over it.
        fn taken(name: &Path, base: &Path) -> Vec<&'static str> {
            let (away, over) = (base.join("away"), base.join("over"));
            fs::write(&over, "another").expect("another file");
            let calls = [
                ("removed", fs::remove_file(name)),
                ("moved", fs::rename(name, &away)),
                ("replaced", fs::rename(&over, name)),
            ];
            calls
                .into_iter()
                .filter_map(|(what, done)| done.is_ok().then_some(what))
                .collect()
        }

        /// What a move relies on: the name a file is held by stays, also when the file's second name goes.
        #[test]
        fn a_file_that_is_kept_keeps_the_name_it_was_opened_by() {
            let s = Shelves::new("kept");
            let (here, there) = (s.active.path().join(NAME), s.archived.path().join(NAME));
            fs::write(&here, "report").expect("report");
            let kept = s.active.keep(NAME).expect("kept");
            assert_eq!(taken(&here, &s.base.0), [""; 0]);
            // The second name goes on NTFS, and stays on a drive that counts per file: either will do.
            let ways: [fn(&Path, &Path) -> io::Result<()>; 2] = [
                |there, _| fs::remove_file(there),
                |there, here| fs::rename(there, here),
            ];
            for go in ways {
                let _ = fs::remove_file(&there);
                fs::hard_link(&here, &there).expect("second name");
                assert_eq!(taken(&here, &s.base.0), [""; 0]);
                let _ = go(&there, &here);
                assert_eq!(taken(&here, &s.base.0), [""; 0]);
                assert_eq!(fs::read_to_string(&here).expect("read"), "report");
            }
            drop(kept);
        }

        /// What finishing a move relies on: neither name goes while both are looked at.
        #[test]
        fn a_file_that_is_kept_by_both_names_keeps_both() {
            let s = Shelves::new("kept-both");
            let (here, there) = (s.active.path().join(NAME), s.archived.path().join(NAME));
            fs::write(&here, "report").expect("report");
            fs::hard_link(&here, &there).expect("second name");
            let kept = s.active.keep_both(NAME, &s.archived).expect("kept");
            for name in [&here, &there] {
                assert_eq!(taken(name, &s.base.0), [""; 0], "{}", name.display());
                assert_eq!(fs::read_to_string(name).expect("read"), "report");
            }
            assert!(fs::rename(&here, &there).is_err());
            assert!(fs::rename(&there, &here).is_err());
            drop(kept);
            assert!(s.active.shares(NAME, &s.archived));
        }

        /// What a rename relies on: the file it opens keeps the folder a folder.
        #[test]
        fn a_folder_with_a_file_does_not_become_a_junction() {
            let s = Shelves::new("junction-full");
            fs::write(s.active.join(NAME), "report").expect("report");
            assert!(into_junction(s.active.path(), s.archived.path()).is_err());
            assert_eq!(s.active.read(NAME).expect("read").0, "report");
        }
    }
}
