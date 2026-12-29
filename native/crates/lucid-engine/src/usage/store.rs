// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Writing one of the group's two files: beside it, then renamed, under the common lock, so a reader sees the old
//! file or the new one, whatever happens to the writer.

use std::io;
use std::path::Path;
use std::time::Duration;

use lucid_base::atomic_file::write_atomic;
use lucid_base::common_lock::group_lock;

use crate::log::log;

/// The lock of one write. Its name is not the group's: an engine that owns `usage` holds `locks/usage.lock` for
/// its whole run, and the files may lie in its data folder.
const WRITE_LOCK: &str = "usage-write";
/// How long a write waits for another writer before it is given up; the next change writes again.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// Replaces `path` with `data`, under the lock beside it (`<its folder>/locks/usage-write.lock`).
///
/// # Errors
/// `WouldBlock` when another process held the lock all the time; else what the writing says.
pub(crate) fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let _lock = group_lock(folder, WRITE_LOCK, LOCK_WAIT)?.ok_or(io::ErrorKind::WouldBlock)?;
    write_atomic(path, data).map(|_| ())
}

/// [`replace`] for a file that is only a memory of earlier work: a failure is said and nothing else.
pub(crate) fn remember(path: &Path, data: &[u8]) {
    // Without the folder there is nothing to remember for, as in the original.
    if !path.parent().is_some_and(Path::is_dir) {
        return;
    }
    if let Err(e) = replace(path, data) {
        log(format_args!("could not write {}: {e}", path.display()));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use lucid_base::common_lock::FileLock;

    use super::*;
    use crate::usage::testing::Folder;

    #[test]
    fn nothing_is_written_while_another_holds_the_write_lock() {
        let dir = Folder::new();
        let file = dir.0.join("ledger.json");
        fs::write(&file, "old").expect("written");
        fs::create_dir_all(dir.0.join("locks")).expect("made");
        // As another writer of this process or any other holds it.
        let held = FileLock::try_acquire(&dir.0.join("locks/usage-write.lock"))
            .expect("usable")
            .expect("free");
        let err = replace(&file, b"new").expect_err("held");
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(fs::read(&file).expect("there"), b"old");
        drop(held);
        replace(&file, b"new").expect("free again");
        assert_eq!(fs::read(&file).expect("there"), b"new");
    }

    /// A file of one version, large enough that writing it takes a while.
    fn version(n: u32) -> Vec<u8> {
        format!("{{\"n\":{n},\"pad\":\"{}\"}}", "x".repeat(2 << 20)).into_bytes()
    }

    /// Set by the test below in the process it kills.
    const WRITER: &str = "LUCID_TEST_USAGE_WRITER";

    #[test]
    fn a_writer_killed_in_the_middle_leaves_a_whole_file_and_a_free_lock() {
        // The other process: it writes one version after another until it is killed.
        if let Some(file) = std::env::var_os(WRITER) {
            let end = Instant::now() + Duration::from_secs(20);
            for n in 1.. {
                // Windows may refuse the rename while the test reads; the file then stays as it was.
                let _ = replace(file.as_ref(), &version(n));
                if Instant::now() > end {
                    return;
                }
            }
        }
        let dir = Folder::new();
        let file = dir.0.join("ledger.json");
        let mut unfinished = 0;
        for round in 0..100_u64 {
            replace(&file, &version(0)).expect("the lock is free");
            let mut writer = Command::new(std::env::current_exe().expect("this program"))
                .args(["usage::store::tests::a_writer_killed_in_the_middle_leaves_a_whole_file_and_a_free_lock", "--exact"])
                .env(WRITER, &file)
                .stdout(Stdio::null())
                .spawn()
                .expect("starts");
            let start = Instant::now();
            // Once it has written its first version, kill it at another point of a later write each round.
            while fs::read(&file).is_ok_and(|b| b.starts_with(b"{\"n\":0,")) {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "the writer writes nothing"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_micros(round * 137 % 9000));
            writer.kill().expect("killed");
            writer.wait().expect("ended");
            let left = fs::read(&file).expect("there");
            let n: u32 = std::str::from_utf8(&left[5..left.len().min(20)])
                .ok()
                .and_then(|t| t.split(',').next()?.parse().ok())
                .expect("a version");
            assert!(
                left == version(n),
                "round {round}: a torn file of {} bytes",
                left.len()
            );
            for entry in fs::read_dir(&dir.0).expect("listed").flatten() {
                if entry.file_name().to_string_lossy().ends_with(".tmp") {
                    unfinished += 1;
                    fs::remove_file(entry.path()).expect("removed");
                }
            }
        }
        assert!(
            unfinished > 0,
            "no round killed the writer in the middle of a write"
        );
    }

    /// An engine that owns the group holds its lock for its whole run, and the data folder may be the files' folder.
    #[test]
    fn a_write_goes_through_beside_the_run_lock_of_the_group() {
        let dir = Folder::new();
        let _run = group_lock(&dir.0, "usage", Duration::ZERO)
            .expect("usable")
            .expect("free");
        let file = dir.0.join("ledger.json");
        let start = Instant::now();
        replace(&file, b"new").expect("no wait");
        remember(&file, b"newer");
        assert!(start.elapsed() < LOCK_WAIT, "it waited");
        assert_eq!(fs::read(&file).expect("there"), b"newer");
    }

    #[test]
    fn a_missing_folder_is_not_made() {
        let dir = Folder::new();
        let file = dir.0.join("none/ledger.json");
        remember(&file, b"x");
        assert!(!dir.0.join("none").exists());
    }
}
