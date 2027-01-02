// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The feed files a release holds, in the form electron-updater reads: `latest.yml` (Windows), `latest-mac.yml`,
//! `latest-linux.yml`.
//!
//! The `AppImage` is not among the `files` of `latest-linux.yml` but under `appImage`, a key only the Rust updater
//! reads. It needs glibc 2.35, the feed cannot say so to the old app, and the old app's `AppImageUpdater` deletes
//! the running file before the new one has run. So an old `AppImage` gets no file and stays as it is.

use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest as _, Sha512};

use super::Result;

/// Writes into `work` the feed file of each system that has a file among `files`.
pub(crate) fn write(work: &Path, files: &[PathBuf], version: &str, now: SystemTime) -> Result<()> {
    for (feed, text) in texts(files, version, now)? {
        std::fs::write(work.join(feed), text).map_err(|e| format!("{feed}: {e}"))?;
    }
    Ok(())
}

/// The name and text of each feed file `files` give; `release-check` holds a finished set against them.
pub(crate) fn texts(
    files: &[PathBuf],
    version: &str,
    now: SystemTime,
) -> Result<Vec<(&'static str, String)>> {
    let named = |ends: &str| {
        files
            .iter()
            .filter_map(|p| Some((p, p.file_name()?.to_str()?)))
            .find(|(_, name)| name.ends_with(ends))
    };
    // What each system's updater downloads: never the MSI, never the tar.gz. The first is the one `path` names.
    let mut out = Vec::new();
    for (feed, names, apart) in [
        ("latest.yml", &["LucidAgent-Setup.exe"][..], None),
        ("latest-mac.yml", &["LucidAgent-mac-arm64.zip"], None),
        ("latest-linux.yml", &[".deb", ".rpm"], named(".AppImage")),
    ] {
        let listed: Vec<_> = names.iter().filter_map(|n| named(n)).collect();
        if !listed.is_empty() || apart.is_some() {
            out.push((feed, render(&listed, apart, version, now)?));
        }
    }
    Ok(out)
}

/// The feed file of `listed`, each a file and its name, and of the `AppImage` if there is one.
fn render(
    listed: &[(&PathBuf, &str)],
    appimage: Option<(&PathBuf, &str)>,
    version: &str,
    now: SystemTime,
) -> Result<String> {
    let mut text = format!("version: {version}\nfiles:\n");
    let mut first = None;
    for &file in listed {
        let sha512 = entry(&mut text, file)?;
        first.get_or_insert((file.1, sha512));
    }
    if let Some((name, sha512)) = first {
        let date = release_date(now);
        let _ = write!(
            text,
            "path: {name}\nsha512: {sha512}\nreleaseDate: '{date}'\n"
        );
    }
    if let Some(file) = appimage {
        text.push_str("appImage:\n");
        entry(&mut text, file)?;
    }
    Ok(text)
}

/// Adds one file to a list of the feed, and gives its hash.
fn entry(text: &mut String, (path, name): (&PathBuf, &str)) -> Result<String> {
    let (sha512, size) = hash(path)?;
    let _ = write!(
        text,
        "  - url: {name}\n    sha512: {sha512}\n    size: {size}\n"
    );
    Ok(sha512)
}

/// The SHA-512 of the file in base64, and its length.
fn hash(path: &Path) -> Result<(String, u64)> {
    let mut hasher = Sha512::new();
    let size = File::open(path)
        .and_then(|mut file| std::io::copy(&mut file, &mut hasher))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((STANDARD.encode(hasher.finalize()), size))
}

/// `now` in UTC as JavaScript's `toISOString` writes it.
fn release_date(now: SystemTime) -> String {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (year, month, day) = civil_from_days(secs / 86_400);
    let (h, m, s, ms) = (
        secs % 86_400 / 3_600,
        secs % 3_600 / 60,
        secs % 60,
        since.subsec_millis(),
    );
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{ms:03}Z")
}

/// The civil date `days` days after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every latest*.yml the work folder holds.
    fn feeds(work: &Path) -> Vec<String> {
        let mut out = std::fs::read_dir(work)
            .expect("read work")
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("latest"))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        out.sort();
        out
    }

    fn file(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write test file");
        path
    }

    /// One temp dir per test, unique so two runs never meet.
    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xtask-feed-test-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// `date -u -d @1798715163` says 2026-12-31T11:06:03Z.
    fn now() -> SystemTime {
        UNIX_EPOCH + std::time::Duration::from_secs(1_798_715_163)
    }

    /// SHA-512 of "abc" in base64: `printf abc | openssl dgst -sha512 -binary | base64 -w0`.
    const ABC_SHA512: &str =
        "3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";

    #[test]
    fn windows_lists_only_the_setup_exe() {
        let dir = temp("win");
        let exe = file(&dir, "LucidAgent-Setup.exe", b"abc");
        let msi = file(&dir, "LucidAgent-2.9.0-x64.msi", b"abc");
        write(&dir, &[exe, msi], "2.8.4", now()).expect("write");

        assert_eq!(feeds(&dir), ["latest.yml"], "no other feed file");
        let latest = std::fs::read_to_string(dir.join("latest.yml")).expect("latest.yml");
        let want = format!(
            "version: 2.8.4\nfiles:\n  - url: LucidAgent-Setup.exe\n    sha512: {ABC_SHA512}\n    size: 3\npath: LucidAgent-Setup.exe\nsha512: {ABC_SHA512}\nreleaseDate: '2026-12-31T11:06:03.000Z'\n"
        );
        assert_eq!(latest, want, "latest.yml text");
    }

    /// `testdata/latest-linux.yml` is also what `desktop/appimage_feed.test.ts` gives the old app's updater.
    #[test]
    fn linux_lists_deb_and_rpm_and_the_appimage_apart() {
        let dir = temp("linux");
        let files = [
            ("LucidAgent.rpm", "rpm"),
            ("LucidAgent.deb", "deb"),
            ("LucidAgent.tar.gz", "tgz"),
            ("LucidAgent.AppImage", "app"),
        ]
        .map(|(name, body)| file(&dir, name, body.as_bytes()));
        write(&dir, &files, "2.9.0", now()).expect("write");

        assert_eq!(feeds(&dir), ["latest-linux.yml"], "no other feed file");
        let latest =
            std::fs::read_to_string(dir.join("latest-linux.yml")).expect("latest-linux.yml");
        let want = include_str!("testdata/latest-linux.yml");
        assert_eq!(latest, want, "latest-linux.yml text");
    }

    #[test]
    fn a_listed_file_that_cannot_be_read_stops_the_feed_and_is_named() {
        let dir = temp("missing");
        let missing = dir.join("LucidAgent-Setup.exe");
        let err = write(&dir, &[missing], "2.8.4", now()).expect_err("should fail");
        assert!(err.contains("LucidAgent-Setup.exe"), "{err}");
        assert_eq!(feeds(&dir), [""; 0]);
    }
}
