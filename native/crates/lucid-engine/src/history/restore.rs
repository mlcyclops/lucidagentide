// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two changes the session routes make to transcripts that are there: bringing an archived one back
//! (`restoreSession`) and removing a folder's extraction sessions (`clearIngestSessions`). Neither ever replaces a
//! file, and neither acts outside the sessions folder and its archive.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;

use lucid_base::atomic_file;

use super::index::{Index, archive_root, within};
use super::list::Folder;
use super::text::{Kind, first_user_text, is_ingest_prompt, parse_row};

/// Bytes of a transcript a sweep reads: what it judges is at the top.
const HEAD_BYTES: u64 = 256 * 1024;

/// What a move came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Restored {
    /// It was not archived.
    NotArchived,
    Done,
    /// Nothing was moved, for this reason.
    Failed(String),
}

/// Moves `from` to `to` without ever replacing a file at `to`. A rename would replace one that was made since we
/// looked; a hard link does not, and where there are none an exclusive copy does not either. The old name goes only
/// after the new one exists.
pub(super) fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    if let Err(e) = fs::hard_link(from, to) {
        if e.kind() == io::ErrorKind::AlreadyExists {
            return Err(e);
        }
        copy_new(from, to)?;
    }
    if let Err(e) = fs::remove_file(from) {
        // The old one is still there: take the new one back, so the session is there once.
        let _ = fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

/// A copy of `from` at `to`, which must not be there.
fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    io::copy(&mut source, &mut target)
        .and_then(|_| target.set_permissions(source.metadata()?.permissions()))
        .inspect_err(|_| drop(fs::remove_file(to)))
}

pub(super) fn refusal(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::AlreadyExists => {
            "a session file with that name is already there; nothing was moved".to_owned()
        }
        // By the code as TypeScript reads it: a file that another program holds is no `ErrorKind` of its own.
        kind => match atomic_file::err_code(e) {
            Some("EBUSY" | "EPERM") => {
                "the session file is in use by a running agent; close it and try again".to_owned()
            }
            Some(code) => format!("could not move the session file ({code})"),
            None => format!("could not move the session file ({kind})"),
        },
    }
}

/// Makes the folder `dir`, a direct child of `root`, unless it is there, and says whether it lies inside `root`.
pub(super) fn folder_inside(root: &Path, dir: &Path) -> io::Result<bool> {
    fs::create_dir_all(dir)?;
    Ok(within(root, dir))
}

/// Brings the archived session `id` back to the sessions folder. `None`: there is no such session.
pub(super) fn restore(index: &Index, root: &Path, id: &str) -> Option<Restored> {
    if index.find(id, root).is_some() {
        return Some(Restored::NotArchived);
    }
    let archive = archive_root(root);
    let from = index.find(id, &archive)?;
    let below = from.strip_prefix(&archive).ok()?;
    let to = root.join(below);
    let moved = to
        .parent()
        .map_or(Ok(false), |dir| folder_inside(root, dir))
        .and_then(|inside| {
            // Reading follows links; moving does not take a file from outside.
            if inside && within(&archive, &from) {
                move_no_replace(&from, &to)
            } else {
                Err(io::Error::other(
                    "its folder leads out of the sessions folder",
                ))
            }
        });
    Some(match moved {
        Ok(()) => Restored::Done,
        Err(e) => Restored::Failed(refusal(&e)),
    })
}

/// Whether the head of `path` is that of an extraction session of `folder` (`headFacts`): both on the same bytes.
fn is_ingest_of(path: &Path, folder: &Folder) -> bool {
    let mut head = Vec::new();
    if File::open(path)
        .and_then(|f| f.take(HEAD_BYTES).read_to_end(&mut head))
        .is_err()
    {
        return false;
    }
    // A line that goes on past the head is not judged.
    if u64::try_from(head.len()).is_ok_and(|n| n >= HEAD_BYTES) {
        head.truncate(
            head.iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |at| at + 1),
        );
    }
    let mut scwd = String::new();
    let mut first_user: Option<bool> = None;
    for line in String::from_utf8_lossy(&head).split('\n') {
        let Ok((row, _)) = parse_row(line) else {
            continue;
        };
        if row["type"] == "session" {
            row["cwd"]
                .as_str()
                .unwrap_or_default()
                .clone_into(&mut scwd);
        } else if row["type"] == "message"
            && first_user.is_none()
            && row["message"]["role"] == "user"
        {
            first_user = Some(is_ingest_prompt(first_user_text(&row["message"])));
        }
        if !scwd.is_empty() && first_user.is_some() {
            break;
        }
    }
    first_user == Some(true) && folder.is(&scwd)
}

/// Removes every extraction session of `folder` and says how many. A real chat is never one.
pub(super) fn clear_ingest(index: &Index, root: &Path, folder: &Folder) -> usize {
    index
        .scan(root)
        .iter()
        .filter(|file| {
            let parsed = &file.parsed;
            parsed.meta.as_ref().is_some_and(|m| m.kind == Kind::Ingest) && folder.is(&parsed.scwd)
        })
        // Asked again of the file as it is now. A link may lead to what is not ours to remove.
        .filter(|file| {
            within(root, &file.path)
                && is_ingest_of(&file.path, folder)
                && fs::remove_file(&file.path).is_ok()
        })
        .count()
}
