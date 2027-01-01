// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The settings file: reading, writing and repairing it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::atomic_file::{with_retry, write_atomic, write_atomic_with};
use lucid_base::common_lock::{FileLock, group_lock_no_link};
use serde_json::Value;

use crate::change::Object;
use crate::json::{JsonError, parse, to_line, to_text};
use crate::vault_names::{Secret, has_plain, take_plain};

/// Why the settings file could not be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FileError {
    /// Reading or writing failed. This says nothing about the content.
    #[error("{0}")]
    Io(#[from] io::Error),
    /// JSON this program cannot hold. The file is not damaged.
    #[error("it holds a number or a nesting this program cannot hold")]
    Unheld,
    /// It is damaged, and there is no copy to use instead.
    #[error("it is damaged, and the owner of the settings has to repair it first")]
    Damaged,
    /// Another program is writing it and was not done in time.
    #[error("another LUCID is writing it")]
    InUse,
    /// The time of the change was over right before the new file would have been put in place.
    #[error("the time for the change is over")]
    Expired,
}

/// How long to wait for another program that writes the file. Its save may wait for a keyring meanwhile.
const WAIT: Duration = Duration::from_secs(5);

/// Whoever changes the settings file, or puts one in place, reads and writes it with this lock held, in Rust and in
/// `desktop/settings_store.ts`. The locks of the vault are taken inside it, never the other way round, and nobody
/// calls another program with it held.
///
/// # Errors
/// [`FileError::InUse`] when another program holds it too long, or the lock file cannot be used: then do not write.
pub fn lock(path: &Path) -> Result<FileLock, FileError> {
    let folder = path.parent().unwrap_or(Path::new(""));
    group_lock_no_link(folder, "settings-file", WAIT)?.ok_or(FileError::InUse)
}

/// What is at the path.
pub(crate) enum Found {
    Missing,
    Good { settings: Object, bytes: Vec<u8> },
    Damaged { bytes: Vec<u8> },
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

/// `<path>.bak`: the generation before.
pub(crate) fn backup(path: &Path) -> PathBuf {
    beside(path, ".bak")
}

fn read_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut again = 0;
    loop {
        return match with_retry(|| std::fs::read(path)) {
            Ok(bytes) => Ok(Some(bytes)),
            // On Windows the name can be gone for a moment while a rename replaces the file. Whoever took that for a
            // profile without settings would go by the defaults. A file that was ever replaced has a `.bak`.
            Err(e)
                if cfg!(windows)
                    && e.kind() == ErrorKind::NotFound
                    && again < 5
                    && backup(path).exists() =>
            {
                again += 1;
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            // A file in the way of a folder of the path: there is no file, as the TypeScript reads it.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                Ok(None)
            }
            Err(e) => Err(e),
        };
    }
}

pub(crate) fn read(path: &Path) -> Result<Found, FileError> {
    let Some(bytes) = read_bytes(path)? else {
        return Ok(Found::Missing);
    };
    // Bytes that are not UTF-8 read as U+FFFD, as every JavaScript reader of the file sees them.
    match parse(&String::from_utf8_lossy(&bytes)) {
        Ok(parsed) => match parsed.value {
            Value::Object(settings) => Ok(Found::Good { settings, bytes }),
            _ => Ok(Found::Damaged { bytes }),
        },
        Err(JsonError::Unheld) => Err(FileError::Unheld),
        Err(JsonError::Invalid) => Ok(Found::Damaged { bytes }),
    }
}

/// The settings for someone who does not repair: the file, else the copy `last`, else `.bak`.
pub(crate) fn read_as_it_is(path: &Path, last: Option<&Object>) -> Result<Object, FileError> {
    match read(path)? {
        Found::Missing => Ok(Object::new()),
        Found::Good { settings, .. } => Ok(settings),
        Found::Damaged { .. } => match last {
            Some(last) => Ok(last.clone()),
            None => match read(&backup(path))? {
                Found::Good { settings, .. } => Ok(settings),
                _ => Err(FileError::Damaged),
            },
        },
    }
}

/// The settings for the owner, who repairs a damaged file: keeps its bytes as `<path>.corrupt-<ms>` and puts `.bak`
/// in its place. Without a usable `.bak` the profile is empty. `bytes` are those of the good file.
pub(crate) fn read_and_repair(
    path: &Path,
    now_ms: i64,
    log: &dyn Fn(&str),
) -> Result<(Object, Option<Vec<u8>>), FileError> {
    repair_with(path, now_ms, log, &|| {})
}

/// [`read_and_repair`]; `meanwhile` runs after the damaged bytes are kept and before they are replaced.
fn repair_with(
    path: &Path,
    now_ms: i64,
    log: &dyn Fn(&str),
    meanwhile: &dyn Fn(),
) -> Result<(Object, Option<Vec<u8>>), FileError> {
    // Someone may put another file in place while this one is repaired; then the new one counts.
    for _ in 0..5 {
        let damaged = match read(path)? {
            Found::Missing => return Ok((Object::new(), None)),
            Found::Good { settings, bytes } => return Ok((settings, Some(bytes))),
            Found::Damaged { bytes } => bytes,
        };
        let restore = match read(&backup(path))? {
            Found::Good { bytes, .. } => Some(bytes),
            _ => None,
        };
        let kept = keep(path, &damaged, now_ms)?;
        meanwhile();
        let mut replaced = false;
        let mut unchanged = || {
            replaced = read_bytes(path)?.as_ref() != Some(&damaged);
            if replaced {
                Err(io::Error::other("the settings file was replaced"))
            } else {
                Ok(())
            }
        };
        let done = match &restore {
            Some(bytes) => write_atomic_with(path, bytes, |from, to| {
                unchanged()?;
                std::fs::rename(from, to)
            })
            .map(drop),
            None => with_retry(|| {
                unchanged()?;
                std::fs::remove_file(path)
            }),
        };
        if replaced {
            // Nothing was lost; the copy is not needed.
            let _ = std::fs::remove_file(&kept);
            continue;
        }
        done?;
        log(match restore {
            Some(_) => "the settings file was damaged; its last copy is back in place",
            None => "the settings file was damaged and there is no copy; starting without settings",
        });
    }
    match read(path)? {
        Found::Good { settings, bytes } => Ok((settings, Some(bytes))),
        Found::Missing => Ok((Object::new(), None)),
        Found::Damaged { .. } => Err(FileError::Damaged),
    }
}

/// Keeps the bytes of a damaged file.
fn keep(path: &Path, bytes: &[u8], now_ms: i64) -> io::Result<PathBuf> {
    let mut at = now_ms;
    loop {
        let kept = beside(path, &format!(".corrupt-{at}"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = match options.open(&kept) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                at += 1;
                continue;
            }
            file => file?,
        };
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        if let Err(e) = written {
            drop(file);
            let _ = std::fs::remove_file(&kept);
            return Err(e);
        }
        return Ok(kept);
    }
}

/// Writes `.bak` and then the file. `in_time` is asked directly before each try of the rename that puts the file in
/// place; when it says no, the file stays as it is.
pub(crate) fn write(
    path: &Path,
    before: Option<&[u8]>,
    settings: &Object,
    in_time: &dyn Fn() -> bool,
    log: &dyn Fn(&str),
) -> Result<(), FileError> {
    write_with(path, before, settings, in_time, log, |from, to| {
        std::fs::rename(from, to)
    })
}

fn write_with(
    path: &Path,
    before: Option<&[u8]>,
    settings: &Object,
    in_time: &dyn Fn() -> bool,
    log: &dyn Fn(&str),
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), FileError> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // An older copy is better than settings that cannot be saved.
    if let Some(before) = before
        && let Err(e) = write_atomic(&backup(path), before)
    {
        log(&format!(
            "the copy of the settings file is not up to date: {e}"
        ));
    }
    let text = to_text(&Value::Object(settings.clone()));
    let mut late = false;
    let written = write_atomic_with(path, text.as_bytes(), |from, to| {
        if !in_time() {
            late = true;
            return Err(io::Error::other("the time is over"));
        }
        rename(from, to)
    });
    if late {
        return Err(FileError::Expired);
    }
    written?;
    // The rename itself has to reach the disk too, before a secret it no longer names is removed.
    #[cfg(unix)]
    if let Some(folder) = path.parent().and_then(|p| std::fs::File::open(p).ok()) {
        let _ = folder.sync_all();
    }
    Ok(())
}

/// Takes secrets out of `.bak` and the kept damaged files: out of the entries where the copy can be read, else every
/// secret the vault holds, by its text. The other bytes stay.
pub(crate) fn clean_copies(path: &Path, vault: &BTreeMap<String, Secret>) -> io::Result<()> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    // The folder may spell the name in another case than the path does.
    let spelled = |name: &std::ffi::OsStr| {
        let name = name.to_string_lossy();
        if cfg!(any(windows, target_os = "macos")) {
            name.to_lowercase()
        } else {
            name.into_owned()
        }
    };
    let name = spelled(name);
    // As written and as JSON writes it, the longest first. A very short one would hit unrelated bytes.
    let mut texts: Vec<String> = vault
        .values()
        .map(Secret::expose)
        .filter(|secret| secret.len() >= 6)
        .flat_map(|secret| {
            let quoted = to_line(&secret.into());
            [secret.to_owned(), quoted[1..quoted.len() - 1].to_owned()]
        })
        .collect();
    texts.sort_by_key(|text| std::cmp::Reverse(text.len()));
    let mut result = Ok(());
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let file = spelled(&entry.file_name());
        let Some(rest) = file.strip_prefix(name.as_str()) else {
            continue;
        };
        if rest != ".bak" && !rest.starts_with(".corrupt-") {
            continue;
        }
        let copy = entry.path();
        let cleaned = match read(&copy) {
            Ok(Found::Good { mut settings, .. }) if has_plain(&settings) => {
                take_plain(&mut settings);
                Some(to_text(&Value::Object(settings)).into_bytes())
            }
            Ok(Found::Damaged { bytes }) => replace_all(&bytes, &texts),
            Ok(_) => None,
            Err(e) => {
                result = Err(io::Error::other(e));
                None
            }
        };
        if let Some(Err(e)) = cleaned.map(|bytes| write_atomic(&copy, &bytes)) {
            result = Err(e);
        }
    }
    result
}

/// `None` when none of the texts is in the bytes.
fn replace_all(bytes: &[u8], texts: &[String]) -> Option<Vec<u8>> {
    const MOVED: &[u8] = b"[moved to OS vault]";
    let mut out = Vec::with_capacity(bytes.len());
    let (mut rest, mut found) = (bytes, false);
    while let Some(first) = rest.first() {
        if let Some(text) = texts.iter().find(|text| rest.starts_with(text.as_bytes())) {
            out.extend_from_slice(MOVED);
            rest = &rest[text.len()..];
            found = true;
        } else {
            out.push(*first);
            rest = &rest[1..];
        }
    }
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_through_a_file_has_no_settings() {
        let dir = std::env::temp_dir().join(format!("lucid-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a folder");
        std::fs::write(dir.join("file"), "x").expect("written");
        let found = read(&dir.join("file").join("s.json"));
        std::fs::remove_dir_all(&dir).expect("it is ours");
        assert!(matches!(found, Ok(Found::Missing)), "{:?}", found.err());
    }

    #[test]
    fn a_reader_never_finds_the_file_missing_while_it_is_replaced() {
        let dir = std::env::temp_dir().join(format!("lucid-settings-{}", uuid::Uuid::new_v4()));
        let path = dir.join("s.json");
        let mut settings = Object::new();
        settings.insert("kept".to_owned(), Value::from("yes"));
        let text = to_text(&Value::Object(settings.clone())).into_bytes();
        let save = || write(&path, Some(&text), &settings, &|| true, &|_| {}).expect("saved");
        save();
        std::thread::scope(|threads| {
            let writer = threads.spawn(|| (0..300).for_each(|_| save()));
            while !writer.is_finished() {
                let read = read_as_it_is(&path, None).expect("read");
                assert_eq!(read, settings);
            }
        });
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn the_time_is_looked_at_before_each_further_try_of_the_rename() {
        let dir = std::env::temp_dir().join(format!("lucid-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("s.json");
        // Someone holds the file open, as on Windows. The time is over after the third try.
        let refused = if cfg!(windows) { 32 } else { 13 };
        let tries = std::cell::Cell::new(0);
        let written = write_with(
            &path,
            None,
            &Object::new(),
            &|| tries.get() < 3,
            &|_| {},
            |_, _| {
                tries.set(tries.get() + 1);
                Err(io::Error::from_raw_os_error(refused))
            },
        );
        assert!(matches!(written, Err(FileError::Expired)), "{written:?}");
        assert_eq!(tries.get(), 3);
        assert_eq!(std::fs::read_dir(&dir).expect("the folder").count(), 0);
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn a_damaged_file_that_is_replaced_during_the_repair_is_left_in_place() {
        for copy in [true, false] {
            let dir = std::env::temp_dir().join(format!("lucid-settings-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("a folder");
            let path = dir.join("s.json");
            std::fs::write(&path, "{").expect("written");
            if copy {
                std::fs::write(backup(&path), r#"{"theme":"copy"}"#).expect("written");
            }
            let (settings, _) = repair_with(&path, 1, &|_| {}, &|| {
                std::fs::write(&path, r#"{"theme":"new"}"#).expect("written");
            })
            .expect("read");
            assert_eq!(settings["theme"], "new", "with a copy: {copy}");
            assert_eq!(std::fs::read(&path).expect("there"), br#"{"theme":"new"}"#);
            assert!(!beside(&path, ".corrupt-1").exists());
            std::fs::remove_dir_all(&dir).expect("removed");
        }
    }
}
