// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Is the machine policy file an administrator's (ADR-R009)? It counts only when nobody else can write it or put
//! another file in its place.

use std::fs::File;
use std::path::Path;
#[cfg(unix)]
use std::path::{Component, PathBuf};

/// Why the machine file at `path`, which is open as `file`, is not an administrator's, or `None` when it is.
pub(super) fn problem(path: &Path, file: &File) -> Option<String> {
    #[cfg(unix)]
    {
        // Only root can put another file at a path whose folders pass.
        let _ = file;
        owner_problem(path, &facts)
    }
    #[cfg(windows)]
    return windows::problem(path, file);
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, file);
        Some("this system cannot say who may write to it".to_owned())
    }
}

/// Who can change a file, or replace a folder and what stands in it, on Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by the tests of its readers"
)]
pub struct WhoCanChange {
    /// The owner, as text (`S-1-5-18`).
    pub owner: String,
    /// The owner is SYSTEM, Administrators or `TrustedInstaller`.
    pub owner_is_system: bool,
    /// Everybody else with such a right but the administrators, as text; empty for an entry that cannot be read. `None`:
    /// everybody has it.
    pub others: Option<Vec<String>>,
}

/// Who can change the file or folder at `path`, which is not followed when it is a link.
///
/// # Errors
/// It cannot be read, or this is not Windows.
pub fn who_can_change(path: &Path) -> std::io::Result<WhoCanChange> {
    #[cfg(windows)]
    {
        let rights = windows::rights_at(path)?;
        let counted = if path.is_dir() { REPLACE } else { CHANGE };
        let others = rights
            .list
            .filter(|_| !rights.bare)
            .map(|list| holders(&list, counted).map(|a| a.sid.clone()).collect());
        Ok(WhoCanChange {
            owner_is_system: is_system(&rights.owner),
            owner: rights.owner,
            others,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

/// What a file system says about a path, without following a link.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by the tests"
)]
pub struct FileFacts {
    /// The user id of the owner; 0 is root.
    pub owner: u32,
    /// The mode bits.
    pub mode: u32,
    /// Where it leads, when it is a link.
    pub link: Option<PathBuf>,
}

#[cfg(unix)]
fn facts(path: &Path) -> std::io::Result<FileFacts> {
    use std::os::unix::fs::MetadataExt;

    let meta = std::fs::symlink_metadata(path)?;
    let link = meta.is_symlink().then(|| std::fs::read_link(path));
    Ok(FileFacts {
        owner: meta.uid(),
        mode: meta.mode(),
        link: link.transpose()?,
    })
}

/// Why the file at `path` is not root's alone, or `None` when it is: root owns the file and every folder on the way,
/// and nobody else can write to them. A folder that others can write is fine when it has the sticky bit and the entry
/// below it belongs to root. The way goes through every link, so the folders of the real path count as well as those of
/// the links. `look` says what stands at a path.
#[cfg(unix)]
pub fn owner_problem(
    path: &Path,
    look: &dyn Fn(&Path) -> std::io::Result<FileFacts>,
) -> Option<String> {
    const OTHERS: u32 = 0o022;
    const STICKY: u32 = 0o1000;
    const MAX_LINKS: u32 = 40;

    let unknown = |p: &Path, e: &std::io::Error| {
        Some(format!("it is not known who owns {} ({e})", p.display()))
    };
    let Ok(path) = std::path::absolute(path) else {
        return Some("its folder is not known".to_owned());
    };
    // The parts still to go, the next one last.
    let parts = |p: &Path| -> Vec<PathBuf> {
        let all = p.components().rev();
        all.map(|c| Path::new(c.as_os_str()).to_path_buf())
            .collect()
    };
    let mut left = parts(&path);
    let mut at = PathBuf::from("/");
    let mut links = 0;
    while let Some(part) = left.pop() {
        match part.components().next() {
            Some(Component::RootDir) => {
                at = PathBuf::from("/");
                continue;
            }
            Some(Component::ParentDir) => {
                at.pop();
                continue;
            }
            Some(Component::Normal(_)) => {}
            _ => continue,
        }
        let folder = match look(&at) {
            Ok(folder) => folder,
            Err(e) => return unknown(&at, &e),
        };
        let next = at.join(&part);
        let entry = match look(&next) {
            Ok(entry) => entry,
            Err(e) => return unknown(&next, &e),
        };
        if folder.owner != 0 {
            return Some(format!("its folder {} is not root's", at.display()));
        }
        if folder.mode & OTHERS != 0 && (folder.mode & STICKY == 0 || entry.owner != 0) {
            let at = at.display();
            return Some(format!("group or others can write to its folder {at}"));
        }
        if let Some(target) = &entry.link {
            links += 1;
            if links > MAX_LINKS {
                return Some("it has too many links".to_owned());
            }
            left.extend(parts(target));
            continue;
        }
        if left.is_empty() {
            return if entry.owner != 0 {
                Some("root does not own it".to_owned())
            } else if entry.mode & OTHERS != 0 {
                Some("group or others can write to it".to_owned())
            } else {
                None
            };
        }
        at = next;
    }
    Some("it is a folder".to_owned())
}

/// One entry of an access list.
#[cfg(any(windows, test))]
#[derive(Debug, Clone)]
struct Access {
    kind: u8,
    flags: u8,
    mask: u32,
    /// Who it is for, as text (`S-1-5-18`); empty when the kind is not a plain "allow".
    sid: String,
}

/// What Windows says about an open file or folder.
#[cfg(any(windows, test))]
#[derive(Debug, Clone)]
struct Rights {
    /// The owner, as text (`S-1-5-18`).
    owner: String,
    /// `None` when there is no access list, which lets everyone in.
    list: Option<Vec<Access>>,
    /// It is a link, a junction or another reparse point.
    link: bool,
    /// Its file system keeps no owners and no access lists (FAT).
    bare: bool,
}

/// The rights to replace, remove or take over a folder, or what stands in it: `FILE_DELETE_CHILD`, `DELETE`, `WRITE_DAC`
/// and `WRITE_OWNER`. The rights to add a file or a folder are not among them: they change nothing that is there, and a
/// file that a user adds is the user's.
#[cfg(any(windows, test))]
const REPLACE: u32 = 0x40 | 0x1_0000 | 0x4_0000 | 0x8_0000;
/// [`REPLACE`] and the rights to change a file: `FILE_WRITE_DATA`, `FILE_APPEND_DATA`, `FILE_WRITE_EA` and
/// `FILE_WRITE_ATTRIBUTES`.
#[cfg(any(windows, test))]
const CHANGE: u32 = REPLACE | 0x2 | 0x4 | 0x10 | 0x100;

/// Why the file at `path` is not an administrator's alone, or `None` when it is. Windows or its administrators own the
/// file and every folder up to the drive; nobody but them and the domain's administrators can change the file
/// ([`CHANGE`]) or replace what stands in a folder ([`REPLACE`]); and nothing on the way is a link. `look` says what
/// Windows knows about a path, `name` gives the name of an account.
#[cfg(any(windows, test))]
fn access_problem(
    path: &Path,
    look: &dyn Fn(&Path) -> std::io::Result<Rights>,
    name: &dyn Fn(&str) -> String,
) -> Option<String> {
    path.ancestors().enumerate().find_map(|(i, at)| {
        let shown = at.display();
        let rights = match look(at) {
            Ok(rights) => rights,
            Err(e) => return Some(format!("it is not known who may write to {shown} ({e})")),
        };
        if rights.link {
            return Some(format!(
                "{shown} is a link or a junction; an administrator has to put the file and its folders there themselves"
            ));
        }
        if rights.bare {
            return Some(format!(
                "the file system of {shown} keeps no access rights; an administrator has to put the file on an NTFS drive"
            ));
        }
        let (counted, remedy) = if i == 0 {
            (CHANGE, "remove it, or make Administrators its owner if it is the organization's")
        } else {
            (REPLACE, "make Administrators its owner")
        };
        let owner = name(&rights.owner);
        if !is_system(&rights.owner) {
            return Some(format!(
                "{shown} belongs to {owner}; an administrator has to {remedy}. The owner is changed in Explorer: \
                 Properties, Security, Advanced, Change next to Owner."
            ));
        }
        let who = match &rights.list {
            None => "everybody".to_owned(),
            Some(list) => name(&holders(list, counted).next()?.sid),
        };
        let who = if who.is_empty() {
            "an unknown account".to_owned()
        } else {
            who
        };
        Some(format!(
            "{who} can change or replace {shown}, which belongs to {owner}; an administrator has to take that right away"
        ))
    })
}

/// SYSTEM, Administrators or `TrustedInstaller`.
#[cfg(any(windows, test))]
fn is_system(sid: &str) -> bool {
    matches!(
        sid,
        "S-1-5-18"
            | "S-1-5-32-544"
            | "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
    )
}

/// Domain Admins (512) or Enterprise Admins (519) of a domain.
#[cfg(any(windows, test))]
fn is_domain_admin(sid: &str) -> bool {
    let Some(parts) = sid.strip_prefix("S-1-5-21-") else {
        return false;
    };
    let parts: Vec<&str> = parts.split('-').collect();
    matches!(parts.as_slice(), [_, _, _, "512" | "519"])
}

/// The entries that give somebody other than an administrator one of the rights in `counted`. An entry that is only
/// there to be inherited gives nothing here: what the file got from it stands in the file's own list.
#[cfg(any(windows, test))]
fn holders(list: &[Access], counted: u32) -> impl Iterator<Item = &Access> {
    const INHERIT_ONLY: u8 = 0x8;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    // FILE_ALL_ACCESS and FILE_GENERIC_WRITE.
    let real = move |mask: u32| {
        let all = if mask & GENERIC_ALL == 0 {
            0
        } else {
            0x1f_01ff
        };
        let write = if mask & GENERIC_WRITE == 0 {
            0
        } else {
            0x12_0116
        };
        mask | all | write
    };
    // Denials (1, 6, 10, 12) and audit entries only take rights away or say nothing about them.
    let grants = |kind: u8| !matches!(kind, 1 | 2 | 3 | 6 | 7 | 8 | 10 | 12..=21);
    // CREATOR OWNER and OWNER RIGHTS speak of the owner, who is checked by itself.
    let is_owner = |sid: &str| matches!(sid, "S-1-3-0" | "S-1-3-4");
    list.iter().filter(move |a| {
        grants(a.kind)
            && a.flags & INHERIT_ONLY == 0
            && real(a.mask) & counted != 0
            && !(is_system(&a.sid) || is_domain_admin(&a.sid) || is_owner(&a.sid))
    })
}

#[cfg(windows)]
mod windows {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSidToSidW, GetSecurityInfo, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce, LookupAccountSidW,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    };
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;

    use super::{Access, Rights, access_problem};

    const READ_CONTROL: u32 = 0x2_0000;
    /// Opens a folder too.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    /// Opens a link itself, not where it leads.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_PERSISTENT_ACLS: u32 = 0x8;

    /// The file is judged by the handle its text is read from, each folder by a handle of its own.
    pub(super) fn problem(path: &Path, file: &File) -> Option<String> {
        let Ok(path) = std::path::absolute(path) else {
            return Some("its folder is not known".to_owned());
        };
        let look = |at: &Path| {
            if at == path {
                // Its folders are on the same drive: a drive mounted in a folder is a reparse point.
                return if keeps_rights(file)? {
                    rights(file)
                } else {
                    Ok(Rights {
                        owner: String::new(),
                        list: None,
                        link: false,
                        bare: true,
                    })
                };
            }
            folder_rights(at)
        };
        access_problem(&path, &look, &|sid| {
            account(sid).unwrap_or_else(|| sid.to_owned())
        })
    }

    fn open(at: &Path) -> io::Result<File> {
        OpenOptions::new()
            .access_mode(READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(at)
    }

    fn folder_rights(at: &Path) -> io::Result<Rights> {
        rights(&open(at)?)
    }

    /// The rights of a file or folder, and whether its file system keeps any.
    pub(super) fn rights_at(at: &Path) -> io::Result<Rights> {
        let file = open(at)?;
        let bare = !keeps_rights(&file)?;
        Ok(Rights {
            bare,
            ..rights(&file)?
        })
    }

    /// Frees what `GetSecurityInfo` and the SID functions gave.
    struct Local(*mut core::ffi::c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a function that asks its caller for LocalFree, and is freed once.
            unsafe { LocalFree(self.0) };
        }
    }

    /// Does the file system of this open file keep owners and access lists?
    fn keeps_rights(file: &File) -> io::Result<bool> {
        let mut flags = 0;
        // SAFETY: the handle is open, `flags` is a local variable, and null is allowed for what is not asked for.
        let known = unsafe {
            GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &raw mut flags,
                null_mut(),
                0,
            )
        };
        if known == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(flags & FILE_PERSISTENT_ACLS != 0)
    }

    fn rights(file: &File) -> io::Result<Rights> {
        let link = file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let (owner, list) = security(file)?;
        Ok(Rights {
            owner,
            list,
            link,
            bare: false,
        })
    }

    fn security(file: &File) -> io::Result<(String, Option<Vec<Access>>)> {
        let mut owner: PSID = null_mut();
        let mut list: *mut ACL = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the handle is open for READ_CONTROL, and each pointer is to a local variable or null where allowed.
        let status = unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &raw mut owner,
                null_mut(),
                &raw mut list,
                null_mut(),
                &raw mut descriptor,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status.cast_signed()));
        }
        // `owner` and `list` point into it.
        let _descriptor = Local(descriptor);
        let owner = sid_text(owner)?;
        if list.is_null() {
            return Ok((owner, None));
        }
        // SAFETY: not null, and GetSecurityInfo gave a valid list that lives as long as the descriptor.
        let count = unsafe { (*list).AceCount };
        let entries: io::Result<Vec<Access>> = (0..u32::from(count))
            .map(|index| access(list, index))
            .collect();
        Ok((owner, Some(entries?)))
    }

    fn access(list: *const ACL, index: u32) -> io::Result<Access> {
        let mut entry = null_mut();
        // SAFETY: `list` is valid (see `rights`), and `entry` is a local variable.
        if unsafe { GetAce(list, index, &raw mut entry) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let entry: *const ACCESS_ALLOWED_ACE = entry.cast_const().cast();
        // SAFETY: GetAce gave a valid entry, and every kind of entry starts with this header.
        let header = unsafe { (*entry).Header };
        // SAFETY: the same; the mask follows the header in every kind.
        let mask = unsafe { (*entry).Mask };
        // Kinds 0 (allow) and 9 (allow with a condition) hold the SID right after the mask.
        let sid = if matches!(header.AceType, 0 | 9) {
            // SAFETY: only the address is taken, inside the entry.
            sid_text(unsafe { &raw const (*entry).SidStart }.cast_mut().cast())?
        } else {
            String::new()
        };
        Ok(Access {
            kind: header.AceType,
            flags: header.AceFlags,
            mask,
            sid,
        })
    }

    fn sid_text(sid: PSID) -> io::Result<String> {
        let mut text = null_mut();
        // SAFETY: `sid` is a valid SID inside the descriptor, and `text` is a local variable.
        if unsafe { ConvertSidToStringSidW(sid, &raw mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _text = Local(text.cast());
        let mut out = String::new();
        let mut at = text.cast_const();
        loop {
            // SAFETY: the text ends with a zero, and nothing after it is read.
            let unit = unsafe { *at };
            // The text of a SID is ASCII.
            let Some(c) = char::from_u32(unit.into()).filter(|c| *c != '\0') else {
                return Ok(out);
            };
            out.push(c);
            // SAFETY: the zero has not been reached, so the next character is inside.
            at = unsafe { at.add(1) };
        }
    }

    /// `DOMAIN\\name` of an account, for the message; `None` when Windows does not know it.
    fn account(sid: &str) -> Option<String> {
        let sid: Vec<u16> = sid.encode_utf16().chain([0]).collect();
        let mut binary: PSID = null_mut();
        // SAFETY: the text ends with a zero, and `binary` is a local variable.
        if unsafe { ConvertStringSidToSidW(sid.as_ptr(), &raw mut binary) } == 0 {
            return None;
        }
        let _binary = Local(binary);
        let (mut name, mut domain) = ([0_u16; 257], [0_u16; 257]);
        let (mut name_len, mut domain_len, mut kind) = (257, 257, 0);
        // SAFETY: the SID is valid, and each buffer has the length that is given with it.
        let known = unsafe {
            LookupAccountSidW(
                null_mut(),
                binary,
                name.as_mut_ptr(),
                &raw mut name_len,
                domain.as_mut_ptr(),
                &raw mut domain_len,
                &raw mut kind,
            )
        };
        if known == 0 {
            return None;
        }
        let text = |buffer: &[u16]| {
            let end = buffer.iter().position(|c| *c == 0);
            String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())])
        };
        Some(match text(&domain).as_str() {
            "" => text(&name),
            domain => format!("{domain}\\{}", text(&name)),
        })
    }

    #[cfg(test)]
    mod tests {
        use std::fs::File;
        use std::path::{Path, PathBuf};
        use std::process::Command;

        use super::super::is_system;
        use super::{folder_rights, problem};

        fn found(path: &Path) -> Option<String> {
            problem(path, &File::open(path).expect("the file opens"))
        }

        #[test]
        fn a_file_of_windows_passes_and_one_in_the_users_temp_folder_does_not() {
            let system = Path::new(r"C:\Windows\System32\kernel32.dll");
            let why = found(system);
            // Needs a drive `C:\` that belongs to Windows or its administrators, as Windows sets it up. On a PC
            // where it belongs to somebody else, a file of Windows is refused as well, and the reason names the drive.
            let root = folder_rights(Path::new(r"C:\")).expect("the rights of the drive");
            if is_system(&root.owner) {
                assert!(why.is_none(), "kernel32.dll does not pass: {why:?}");
            } else {
                println!(
                    "C:\\ belongs to {}: checking that it is refused",
                    root.owner
                );
                let why = why.expect("a drive of somebody else is refused");
                assert!(why.starts_with(r"C:\ belongs to "), "{why}");
            }
            let name = format!("lucid-machine-file-{}.json", std::process::id());
            let own = std::env::temp_dir().join(name);
            std::fs::write(&own, "{}").expect("write");
            let why = found(&own);
            std::fs::remove_file(&own).expect("cleanup");
            assert!(why.is_some(), "the user can write there");
        }

        /// A folder under `C:\ProgramData` with a policy file that Administrators own, removed on drop.
        struct Folder(PathBuf);

        impl Folder {
            fn new(name: &str) -> Self {
                let name = format!("lucid-machine-file-{name}-{}", std::process::id());
                let folder = Path::new(r"C:\ProgramData").join(name);
                std::fs::create_dir(&folder).expect("a folder");
                let made = Self(folder);
                std::fs::write(made.file(), "{}").expect("write");
                // What an administrator makes by hand can belong to that person, who then also has an entry of their
                // own in the list. The folder comes first: the file takes its rights from there.
                for place in [&made.0, &made.file()] {
                    let place = place.to_str().expect("UTF-8");
                    run("icacls", &[place, "/setowner", "*S-1-5-32-544"]);
                    run("icacls", &[place, "/reset"]);
                }
                made
            }
            fn file(&self) -> PathBuf {
                self.0.join("managed-config.json")
            }
        }

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn run(program: &str, args: &[&str]) {
            let out = Command::new(program).args(args).output().expect("it runs");
            assert!(out.status.success(), "{program} {args:?}: {out:?}");
        }

        /// The rights stay as `C:\ProgramData` hands them down. The CI runner is an administrator; another user cannot
        /// set this up.
        #[test]
        fn a_folder_an_administrator_makes_under_programdata_passes_until_users_can_replace_the_file()
         {
            if std::env::var_os("CI").is_none() {
                return;
            }
            let made = Folder::new("rights");
            assert_eq!(found(&made.file()), None);
            let folder = made.0.to_str().expect("UTF-8");
            run("icacls", &[folder, "/grant", "*S-1-5-32-545:(DC)"]);
            let why = found(&made.file()).expect("users can delete the file");
            assert!(
                why.contains(folder) && !why.contains("S-1-5-32-545"),
                "{why}"
            );
        }

        #[test]
        fn a_junction_on_the_way_does_not_pass() {
            if std::env::var_os("CI").is_none() {
                return;
            }
            let made = Folder::new("real");
            // The file passes, so what is refused below is the way to it.
            assert_eq!(found(&made.file()), None);
            let link = made.0.with_extension("link");
            let (link, target) = (
                link.to_str().expect("UTF-8"),
                made.0.to_str().expect("UTF-8"),
            );
            run("cmd", &["/c", "mklink", "/J", link, target]);
            let why = found(&Path::new(link).join("managed-config.json"));
            std::fs::remove_dir(link).expect("cleanup");
            assert!(why.is_some_and(|w| w.contains("is a link or a junction")));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;

    use super::{Access, CHANGE, REPLACE, Rights, access_problem, holders};
    use crate::json::Value;

    const CASES: &str = include_str!("../../../../fixtures/policy_cases/machine_file_owner.json");

    #[test]
    fn each_right_counts_by_itself_and_every_kind_of_entry_that_can_give_one() {
        let found = |kind, mask, counted| {
            let sid = if kind == 0 { "S-1-5-32-545" } else { "" }.to_owned();
            let entry = Access {
                kind,
                flags: 0,
                mask,
                sid,
            };
            holders(&[entry], counted).next().is_some()
        };
        for kind in [0, 4, 5, 9, 11, 200] {
            for mask in [0x40, 0x1_0000, 0x4_0000, 0x8_0000, 0x1000_0000] {
                assert!(found(kind, mask, REPLACE), "{kind} {mask:x}");
                assert!(found(kind, mask, CHANGE), "{kind} {mask:x}");
            }
            for mask in [0x2, 0x4, 0x10, 0x100, 0x4000_0000] {
                assert!(!found(kind, mask, REPLACE), "{kind} {mask:x}");
                assert!(found(kind, mask, CHANGE), "{kind} {mask:x}");
            }
        }
        assert!(!found(1, 0x1f_01ff, CHANGE), "a denial");
    }

    fn text(v: &Value, key: &str) -> Option<String> {
        v.get(key).and_then(Value::as_str).map(str::to_owned)
    }

    fn rights(entry: &Value) -> Rights {
        let hex = |v: &Value, key: &str| {
            let digits = text(v, key).expect("a number");
            u32::from_str_radix(digits.trim_start_matches("0x"), 16).expect("hex")
        };
        let on = |key: &str| entry.get(key).and_then(Value::as_bool) == Some(true);
        let list = entry.get("access").and_then(Value::as_array).map(|list| {
            list.iter()
                .map(|a| Access {
                    kind: u8::try_from(hex(a, "kind")).expect("a kind"),
                    flags: u8::try_from(hex(a, "flags")).expect("flags"),
                    mask: hex(a, "mask"),
                    sid: text(a, "sid").expect("a sid"),
                })
                .collect()
        });
        Rights {
            owner: text(entry, "owner").expect("an owner"),
            list,
            link: on("reparsePoint"),
            bare: on("noRights"),
        }
    }

    #[test]
    fn every_windows_owner_case() {
        let cases = Value::parse(CASES).expect("the case file parses");
        let cases = cases.as_array().expect("a list").iter();
        let cases: Vec<&Value> = cases
            .filter(|c| text(c, "system").as_deref() == Some("windows"))
            .collect();
        assert!(cases.len() > 25, "{}", cases.len());
        let mut failed = Vec::new();
        for case in cases {
            let entries = case.get("entries").expect("entries");
            let look = |path: &Path| -> io::Result<Rights> {
                let entry = entries.get(path.to_str().expect("UTF-8"));
                Ok(rights(entry.ok_or(io::ErrorKind::PermissionDenied)?))
            };
            let path = text(case, "path").expect("a path");
            let problem = access_problem(Path::new(&path), &look, &str::to_owned);
            let used = text(case, "expect").as_deref() == Some("used");
            // The reason names the place and the account.
            let named = text(case, "names").is_none_or(|names| {
                let why = problem.as_deref().unwrap_or_default();
                names.split(' ').all(|n| why.contains(n))
            });
            if problem.is_none() != used || !named {
                failed.push(format!("{:?}: {problem:?}", text(case, "id")));
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }
}
