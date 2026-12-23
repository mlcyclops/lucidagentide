// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Is the machine policy file an administrator's (ADR-R009)? It counts only when nobody else can write it or put
//! another file in its place.

use std::path::Path;
#[cfg(unix)]
use std::path::{Component, PathBuf};

/// Why the machine file at `path` is not an administrator's, or `None` when it is.
pub(super) fn problem(path: &Path) -> Option<String> {
    #[cfg(unix)]
    return owner_problem(path, &facts);
    #[cfg(windows)]
    return windows::problem(path);
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Some("this system cannot say who may write to it".to_owned())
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

/// Does somebody other than Windows and its administrators own this file or folder, or may they write to it? `list` is
/// `None` when there is no access list, which lets everyone in.
#[cfg(any(windows, test))]
fn rights_problem(owner: &str, list: Option<&[Access]>) -> Option<&'static str> {
    const INHERIT_ONLY: u8 = 0x8;
    // Write data or add a file, append or add a folder, write attributes (both kinds), delete a child, delete, change
    // the rights, change the owner, all, write.
    const WRITE: u32 = 0x2
        | 0x4
        | 0x10
        | 0x100
        | 0x40
        | 0x1_0000
        | 0x4_0000
        | 0x8_0000
        | 0x1000_0000
        | 0x4000_0000;

    // SYSTEM, Administrators, TrustedInstaller.
    let trusted = |sid: &str| {
        matches!(
            sid,
            "S-1-5-18"
                | "S-1-5-32-544"
                | "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
        )
    };
    // CREATOR OWNER and OWNER RIGHTS speak of the owner, who is checked above.
    let is_owner = |sid: &str| matches!(sid, "S-1-3-0" | "S-1-3-4");
    // Denials (1, 6, 10, 12) and audit entries only take rights away or say nothing about them.
    let grants = |kind: u8| !matches!(kind, 1 | 2 | 3 | 6 | 7 | 8 | 10 | 12..=21);

    if !trusted(owner) {
        return Some("an administrator does not own");
    }
    let open = list.is_none_or(|list| {
        list.iter().any(|a| {
            grants(a.kind)
                && a.flags & INHERIT_ONLY == 0
                && a.mask & WRITE != 0
                && !(trusted(&a.sid) || is_owner(&a.sid))
        })
    });
    open.then_some("others than administrators can write to")
}

#[cfg(windows)]
mod windows {
    use std::fs::OpenOptions;
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID,
    };

    use super::{Access, rights_problem};

    const READ_CONTROL: u32 = 0x2_0000;
    /// Opens a folder too.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    /// The file, its folder, and the folder of the real file when a link leads there.
    pub(super) fn problem(path: &Path) -> Option<String> {
        let unknown = |e: &io::Error| format!("it is not known who may write to it ({e})");
        let real = match path.canonicalize() {
            Ok(real) => real,
            Err(e) => return Some(unknown(&e)),
        };
        let places = [
            (Some(path), "it"),
            (path.parent(), "its folder"),
            (real.parent(), "its real folder"),
        ];
        places.into_iter().find_map(|(place, name)| {
            let Some(place) = place else {
                return Some("its folder is not known".to_owned());
            };
            match rights(place) {
                Ok((owner, list)) => {
                    rights_problem(&owner, list.as_deref()).map(|why| format!("{why} {name}"))
                }
                Err(e) => Some(unknown(&e)),
            }
        })
    }

    /// Frees what `GetSecurityInfo` and `ConvertSidToStringSidW` gave.
    struct Local(*mut core::ffi::c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a function that asks its caller for LocalFree, and is freed once.
            unsafe { LocalFree(self.0) };
        }
    }

    /// The owner and the access list of a file or folder, read from one open handle.
    fn rights(path: &Path) -> io::Result<(String, Option<Vec<Access>>)> {
        let file = OpenOptions::new()
            .access_mode(READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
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

    #[cfg(test)]
    mod tests {
        use super::problem;
        use std::path::Path;

        #[test]
        fn a_file_of_windows_passes_and_one_in_the_users_temp_folder_does_not() {
            let system = Path::new(r"C:\Windows\System32\kernel32.dll");
            assert_eq!(problem(system), None);
            let name = format!("lucid-machine-file-{}.json", std::process::id());
            let own = std::env::temp_dir().join(name);
            std::fs::write(&own, "{}").expect("write");
            let found = problem(&own);
            std::fs::remove_file(&own).expect("cleanup");
            assert!(found.is_some(), "the user can write there");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Access, rights_problem};

    const SYSTEM: &str = "S-1-5-18";
    const USERS: &str = "S-1-5-32-545";

    fn entry(kind: u8, flags: u8, mask: u32, sid: &str) -> Access {
        Access {
            kind,
            flags,
            mask,
            sid: sid.to_owned(),
        }
    }

    #[test]
    fn only_windows_and_its_administrators_may_own_or_write() {
        let full = 0x1f_01ff;
        let read = 0x12_00a9;
        let own = [
            entry(0, 0, full, SYSTEM),
            entry(0, 0, full, "S-1-5-32-544"),
            entry(0, 0, read, USERS),
        ];
        let installer = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
        for owner in [SYSTEM, "S-1-5-32-544", installer] {
            assert_eq!(rights_problem(owner, Some(&own)), None, "{owner}");
        }
        for owner in ["S-1-5-21-1-2-3-1001", USERS, "S-1-1-0", ""] {
            assert!(rights_problem(owner, Some(&own)).is_some(), "{owner}");
        }
        assert!(rights_problem(SYSTEM, None).is_some(), "no access list");
        assert_eq!(rights_problem(SYSTEM, Some(&[])), None, "an empty one");
        // Every right to write counts by itself, and every kind of entry that can give one.
        for mask in [
            0x2,
            0x4,
            0x10,
            0x40,
            0x100,
            0x1_0000,
            0x4_0000,
            0x8_0000,
            0x1000_0000,
            0x4000_0000,
        ] {
            for kind in [0, 4, 5, 9, 11, 200] {
                let list = [entry(kind, 0, mask, if kind == 0 { USERS } else { "" })];
                assert!(
                    rights_problem(SYSTEM, Some(&list)).is_some(),
                    "{kind} {mask:x}"
                );
            }
        }
        // For what is made below it later, for the owner, and a denial.
        for quiet in [
            entry(0, 0x8 | 0x3, full, USERS),
            entry(0, 0, full, "S-1-3-4"),
            entry(1, 0, full, USERS),
        ] {
            assert_eq!(rights_problem(SYSTEM, Some(&[quiet])), None);
        }
    }
}
