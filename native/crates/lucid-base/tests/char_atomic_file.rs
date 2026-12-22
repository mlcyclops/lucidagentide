// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Characterization of `desktop/atomic_file.ts`, which has no TS tests.
#![expect(
    clippy::as_conversions,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use lucid_base::atomic_file::{
    RETRYABLE, WriteStat, err_code, with_retry, write_atomic, write_atomic_with,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
const EPERM: i32 = 1;
#[cfg(unix)]
const ENOENT: i32 = 2;
#[cfg(unix)]
const EACCES: i32 = 13;
#[cfg(unix)]
const EBUSY: i32 = 16;
#[cfg(unix)]
const EEXIST: i32 = 17;
#[cfg(unix)]
const EXDEV: i32 = 18;

/// A fresh, empty, uniquely named directory under the system temp dir.
fn temp_dir(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "lucid-base-char-atomic-{}-{}-{tag}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

fn mtime_ms(p: &Path) -> f64 {
    let d = std::fs::metadata(p)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap();
    d.as_secs_f64() * 1000.0
}

// ---- RETRYABLE ----

#[test]
fn char_atomic_file_retryable_is_eperm_ebusy_eacces_in_order() {
    assert_eq!(RETRYABLE, ["EPERM", "EBUSY", "EACCES"]);
}

// ---- err_code ----

#[cfg(unix)]
#[test]
fn char_atomic_file_err_code_names_raw_os_errors() {
    for (n, name) in [
        (EPERM, "EPERM"),
        (ENOENT, "ENOENT"),
        (EACCES, "EACCES"),
        (EBUSY, "EBUSY"),
        (EEXIST, "EEXIST"),
        (EXDEV, "EXDEV"),
    ] {
        assert_eq!(err_code(&io::Error::from_raw_os_error(n)), Some(name));
    }
}

#[test]
fn char_atomic_file_err_code_is_none_for_an_error_without_an_os_code() {
    assert_eq!(err_code(&io::Error::other("boom")), None);
    assert_eq!(err_code(&io::Error::from(io::ErrorKind::InvalidData)), None);
}

#[test]
fn char_atomic_file_err_code_reads_a_real_fs_failure() {
    let d = temp_dir("errcode");
    let e = std::fs::read(d.join("absent")).unwrap_err();
    assert_eq!(err_code(&e), Some("ENOENT"));
    std::fs::remove_dir_all(d).unwrap();
}

// ---- with_retry ----

#[test]
fn char_atomic_file_with_retry_returns_the_first_success_without_retrying() {
    let mut calls = 0;
    let r = with_retry(|| {
        calls += 1;
        Ok::<_, io::Error>(42)
    });
    assert_eq!(r.unwrap(), 42);
    assert_eq!(calls, 1);
}

#[cfg(unix)]
#[test]
fn char_atomic_file_with_retry_retries_retryable_codes_then_succeeds() {
    let seq = [EBUSY, EPERM, EACCES];
    let mut calls = 0;
    let start = Instant::now();
    let r = with_retry(|| {
        calls += 1;
        match seq.get(calls - 1) {
            Some(&n) => Err(io::Error::from_raw_os_error(n)),
            None => Ok(calls),
        }
    });
    assert_eq!(r.unwrap(), 4);
    assert_eq!(calls, 4);
    // 15 ms sleep between attempts, like Bun.sleepSync(15).
    assert!(start.elapsed() >= Duration::from_millis(45));
}

#[cfg(unix)]
#[test]
fn char_atomic_file_with_retry_gives_up_after_ten_attempts_with_the_last_error() {
    let mut calls = 0;
    let r: io::Result<()> = with_retry(|| {
        calls += 1;
        Err(io::Error::from_raw_os_error(EBUSY))
    });
    assert_eq!(calls, 10);
    assert_eq!(err_code(&r.unwrap_err()), Some("EBUSY"));
}

#[cfg(unix)]
#[test]
fn char_atomic_file_with_retry_rethrows_a_non_retryable_error_at_once() {
    let mut calls = 0;
    let r: io::Result<()> = with_retry(|| {
        calls += 1;
        Err(io::Error::from_raw_os_error(ENOENT))
    });
    assert_eq!(calls, 1);
    assert_eq!(err_code(&r.unwrap_err()), Some("ENOENT"));
}

#[test]
fn char_atomic_file_with_retry_rethrows_an_error_without_a_code_at_once() {
    let mut calls = 0;
    let r: io::Result<()> = with_retry(|| {
        calls += 1;
        Err(io::Error::other("boom"))
    });
    assert_eq!(calls, 1);
    assert_eq!(r.unwrap_err().to_string(), "boom");
}

// ---- write_atomic / write_atomic_with ----

#[test]
fn char_atomic_file_write_atomic_creates_the_file_with_the_bytes() {
    let d = temp_dir("create");
    let p = d.join("settings.json");
    let st = write_atomic(&p, b"{\"a\":1}").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"{\"a\":1}");
    assert_eq!(st.size, 7);
    assert_eq!(names(&d), ["settings.json"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_replaces_existing_content_wholesale() {
    let d = temp_dir("replace");
    let p = d.join("f.txt");
    std::fs::write(&p, "a much longer old content").unwrap();
    write_atomic(&p, "new".as_bytes()).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");
    assert_eq!(names(&d), ["f.txt"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_writes_empty_and_utf8_data_byte_exact() {
    let d = temp_dir("bytes");
    let p = d.join("e");
    assert_eq!(write_atomic(&p, b"").unwrap().size, 0);
    assert_eq!(std::fs::read(&p).unwrap(), b"");
    let text = "ünïcödé ✓ 日本\r\n";
    assert_eq!(
        write_atomic(&p, text.as_bytes()).unwrap().size,
        text.len() as u64
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_stat_matches_the_final_file() {
    let d = temp_dir("stat");
    let p = d.join("f");
    let st: WriteStat = write_atomic(&p, b"12345").unwrap();
    assert_eq!(st.size, std::fs::metadata(&p).unwrap().len());
    // rename keeps the mtime, so the temp file's stat keys the final file.
    assert!((st.mtime_ms - mtime_ms(&p)).abs() < 1.0, "{st:?}");
    std::fs::remove_dir_all(d).unwrap();
}

#[cfg(unix)]
#[test]
fn char_atomic_file_write_atomic_result_is_user_only_0600() {
    use std::os::unix::fs::PermissionsExt;
    let d = temp_dir("mode");
    let p = d.join("vault");
    std::fs::write(&p, "old").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_atomic(&p, b"secret").unwrap();
    let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_renames_a_pid_tagged_temp_sibling() {
    let d = temp_dir("tmpname");
    let p = d.join("target.json");
    let mut seen: Vec<(PathBuf, PathBuf)> = Vec::new();
    write_atomic_with(&p, b"x", |from, to| {
        seen.push((from.to_path_buf(), to.to_path_buf()));
        assert_eq!(std::fs::read(from).unwrap(), b"x");
        std::fs::rename(from, to)
    })
    .unwrap();
    assert_eq!(seen.len(), 1);
    let (from, to) = &seen[0];
    assert_eq!(to, &p);
    let from = from.to_str().unwrap();
    let prefix = format!("{}.{}.", p.to_str().unwrap(), std::process::id());
    let mid = from
        .strip_prefix(&prefix)
        .and_then(|s| s.strip_suffix(".tmp"))
        .unwrap_or_else(|| panic!("temp name {from}"));
    assert_eq!(mid.len(), 8, "{from}");
    assert!(
        mid.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{from}"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_temp_names_differ_between_writes() {
    let d = temp_dir("unique");
    let p = d.join("t");
    let mut froms = Vec::new();
    for _ in 0..2 {
        write_atomic_with(&p, b"x", |from, to| {
            froms.push(from.to_path_buf());
            std::fs::rename(from, to)
        })
        .unwrap();
    }
    assert_ne!(froms[0], froms[1]);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_failed_rename_leaves_old_bytes_and_no_temp() {
    let d = temp_dir("renamefail");
    let p = d.join("f.txt");
    std::fs::write(&p, "old").unwrap();
    let mut calls = 0;
    let r = write_atomic_with(&p, b"new", |_, _| {
        calls += 1;
        Err(io::Error::other("refused"))
    });
    assert_eq!(r.unwrap_err().to_string(), "refused");
    assert_eq!(calls, 1);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "old");
    assert_eq!(names(&d), ["f.txt"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[cfg(unix)]
#[test]
fn char_atomic_file_write_atomic_retries_a_busy_rename() {
    let d = temp_dir("renamebusy");
    let p = d.join("f.txt");
    let mut calls = 0;
    write_atomic_with(&p, b"new", |from, to| {
        calls += 1;
        if calls <= 2 {
            Err(io::Error::from_raw_os_error(EBUSY))
        } else {
            std::fs::rename(from, to)
        }
    })
    .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");
    assert_eq!(names(&d), ["f.txt"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[cfg(unix)]
#[test]
fn char_atomic_file_write_atomic_exhausted_retries_clean_up_the_temp() {
    let d = temp_dir("renameexhaust");
    let p = d.join("f.txt");
    let mut calls = 0;
    let r = write_atomic_with(&p, b"new", |_, _| {
        calls += 1;
        Err(io::Error::from_raw_os_error(EACCES))
    });
    assert_eq!(err_code(&r.unwrap_err()), Some("EACCES"));
    assert_eq!(calls, 10);
    assert!(names(&d).is_empty());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn char_atomic_file_write_atomic_missing_parent_fails_without_calling_rename() {
    let d = temp_dir("noparent");
    let p = d.join("missing").join("f.txt");
    let mut calls = 0;
    let r = write_atomic_with(&p, b"x", |_, _| {
        calls += 1;
        Ok(())
    });
    assert_eq!(err_code(&r.unwrap_err()), Some("ENOENT"));
    assert_eq!(calls, 0);
    assert!(names(&d).is_empty());
    std::fs::remove_dir_all(d).unwrap();
}
