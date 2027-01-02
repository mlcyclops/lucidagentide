// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The data of the released (Electron) app, copied once into this app's own folder.
//!
//! The two apps never share a folder: the old one is only read, so going back to the old app always works.
//! The copy is made beside its place and moved in when it is whole ([`PART`], then [`WHOLE`]), so an app that is
//! ended in the middle of it goes on at its next start.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

use crate::packaged::private_dir;

/// The folder name of the released app's data, beside this app's own.
const OLD: &str = "lucidagentide-desktop";
/// In this app's folder: the old data was taken over, or there was none.
const DONE: &str = "old-data-copied";
/// The copy while it is made.
const PART: &str = "old-data.part";
/// The copy when it is whole and moves to its place.
const WHOLE: &str = "old-data.whole";
/// One of these in this app's folder: it was used before, and its data is not mixed with the old app's.
const USED: [&str; 3] = ["preview-backup-done", "lucid-gui.json", "agent_obs.duckdb"];

/// What is not taken over. Everything else is: a store this list does not know is copied, not lost.
const LEFT: [&str; 48] = [
    // Of the old program and its processes: logs, locks, ports, programs it unpacked, agents it holds.
    "crash-dumps",
    "egress-proxy-port",
    "engine.log",
    "lane-holders",
    "lane-runtime",
    "local-agent-manifest.json",
    "locks",
    "lockfile",
    "lucid-app.endpoint",
    "lucid-app.lock",
    "mxc-requests",
    "omp-start",
    "run-state.json",
    "runtimes",
    "SingletonCookie",
    "SingletonLock",
    "SingletonSocket",
    ".updaterId",
    // Chromium's.
    "blob_storage",
    "Cache",
    "Code Cache",
    "Cookies",
    "Cookies-journal",
    "Crashpad",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "declarative_performance_observer.db",
    "declarative_performance_observer.db-journal",
    "Dictionaries",
    "DIPS",
    "DIPS-journal",
    "GPUCache",
    "GPUPersistentCache",
    "GraphiteDawnCache",
    "IndexedDB",
    "Local State",
    "Local Storage",
    "Network",
    "Network Persistent State",
    "Partitions",
    "Preferences",
    "Service Worker",
    "Session Storage",
    "Shared Dictionary",
    "SharedStorage",
    "Trust Tokens",
    "Trust Tokens-journal",
];

/// The name of the job list, as `packaged::SHARED` lists it and `desktop/scheduled_jobs.ts` writes it.
const JOBS_FILE: &str = "lucid-scheduled-jobs.json";

/// The job list of this user, as the engine and `lucid job` read it: `LUCID_SCHEDULED_JOBS_FILE`, else
/// `<home>/.omp/lucid-scheduled-jobs.json`.
pub(crate) fn jobs_file(home: &Path) -> PathBuf {
    std::env::var_os("LUCID_SCHEDULED_JOBS_FILE")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".omp").join(JOBS_FILE), PathBuf::from)
}

/// Whether the job list holds at least one job, as `ScheduledJob` in `desktop/scheduled_jobs.ts` takes it.
/// Both shapes count: a bare list, or an object with a `jobs` list. A store that cannot be read holds no job.
pub(crate) fn has_jobs(store: &Path) -> bool {
    let Ok(bytes) = fs::read(store) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let jobs = value.get("jobs").unwrap_or(&value).as_array();
    // The same fields `isJob` in `desktop/scheduled_jobs.ts` asks for.
    jobs.is_some_and(|jobs| {
        jobs.iter().any(|job| {
            ["/id", "/name", "/prompt", "/cron", "/target/cwd"]
                .iter()
                .all(|k| job.pointer(k).is_some_and(serde_json::Value::is_string))
        })
    })
}

/// At the first start of this app with the folder `data`: a copy of what the released app keeps in the folder
/// beside it. Returns whether something was copied.
///
/// When something was copied, this is the start after the update: the scheduled jobs ran nowhere between the
/// update and this start (`lucid job` refuses while only the old app's folder exists), so the caller says so once.
///
/// # Errors
/// What the user reads when it cannot be done: the app then does not start, and the next start tries again.
pub(crate) fn take_over(data: &Path) -> Result<bool, String> {
    let done = data.join(DONE);
    if done.exists() {
        return Ok(false);
    }
    let whole = data.join(WHOLE);
    let old = data.with_file_name(OLD);
    let copies = whole.exists() || (old.is_dir() && !USED.iter().any(|f| data.join(f).exists()));
    if copies && !whole.exists() && is_open(&old) {
        return Err(
            "Quit the installed Lucid Agent once, then start this app again. It copies your settings and data from it at its first start, and they must not change meanwhile. Afterwards both can be open."
                .to_owned(),
        );
    }
    let take = || -> io::Result<()> {
        private_dir(data)?;
        if copies {
            if !whole.exists() {
                copy_whole(&old, &data.join(PART))?;
                fs::rename(data.join(PART), &whole)?;
            }
            for entry in fs::read_dir(&whole)? {
                let entry = entry?;
                fs::rename(entry.path(), data.join(entry.file_name()))?;
            }
            fs::remove_dir(&whole)?;
        }
        fs::write(&done, "")
    };
    take().map(|()| copies).map_err(|e| {
        format!(
            "Lucid Agent (Rust) did not start: it could not copy your settings and data from {} ({e}). Nothing in that folder was changed. Start the app again to try once more. To start without your old data, put an empty file named {DONE} into {}.",
            old.display(),
            data.display()
        )
    })
}

/// Whether the released app runs with this folder: it listens on a socket named in it.
#[cfg(unix)]
fn is_open(old: &Path) -> bool {
    // By the link's target: a path to a socket may have only about 100 bytes.
    fs::read_link(old.join("SingletonSocket"))
        .is_ok_and(|at| std::os::unix::net::UnixStream::connect(at).is_ok())
}

/// Whether the released app runs with this folder: it keeps a file in it open that nobody else may open.
#[cfg(windows)]
fn is_open(old: &Path) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    fs::File::open(old.join("lockfile"))
        .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// A file of the old folder, as it was before the copy.
struct Seen {
    path: PathBuf,
    len: u64,
    changed: SystemTime,
}

/// Copies `old` without [`LEFT`] to `to`, which is made anew. An error when a file changed meanwhile: the
/// database is two files that belong together.
fn copy_whole(old: &Path, to: &Path) -> io::Result<()> {
    if to.exists() {
        fs::remove_dir_all(to)?;
    }
    private_dir(to)?;
    let mut seen = Vec::new();
    for entry in fs::read_dir(old)? {
        let entry = entry?;
        let name = entry.file_name();
        // Without regard to case, as two of the three systems name files.
        if !LEFT.iter().any(|l| name.eq_ignore_ascii_case(l)) {
            copy(&entry.path(), &to.join(name), &mut seen)?;
        }
    }
    for file in seen {
        let now = fs::symlink_metadata(&file.path).map_err(|e| at(&file.path, &e))?;
        if now.len() != file.len || now.modified()? != file.changed {
            return Err(io::Error::other(format!(
                "{} changed while it was copied",
                file.path.display()
            )));
        }
    }
    Ok(())
}

/// Copies a file with its mode, a folder with what is in it, and a link as a link. Sockets and the like stay.
fn copy(from: &Path, to: &Path, seen: &mut Vec<Seen>) -> io::Result<()> {
    let meta = fs::symlink_metadata(from).map_err(|e| at(from, &e))?;
    if meta.is_dir() {
        private_dir(to)?;
        for entry in fs::read_dir(from).map_err(|e| at(from, &e))? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()), seen)?;
        }
    } else if meta.is_file() {
        seen.push(Seen {
            path: from.to_owned(),
            len: meta.len(),
            changed: meta.modified()?,
        });
        fs::copy(from, to).map_err(|e| at(from, &e))?;
    }
    #[cfg(unix)]
    if meta.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    }
    Ok(())
}

/// `e`, with the file it is about.
fn at(path: &Path, e: &io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_list_with_a_whole_job_holds_jobs() {
        let store = std::env::temp_dir().join(format!("lod-jobs-{}.json", std::process::id()));
        let job = r#"{"id":"1","name":"n","prompt":"p","cron":"* * * * *","target":{"cwd":"/w"}}"#;
        for (text, holds) in [
            (format!("[{job}]"), true),
            (format!(r#"{{"jobs":[{job}]}}"#), true),
            ("[]".to_owned(), false),
            (r#"{"jobs":[]}"#.to_owned(), false),
            (r#"[{"id":"1"}]"#.to_owned(), false),
            ("damaged".to_owned(), false),
        ] {
            fs::write(&store, &text).unwrap();
            assert_eq!(has_jobs(&store), holds, "{text}");
        }
        fs::remove_file(&store).unwrap();
        assert!(!has_jobs(&store), "no file");
    }

    /// A per-user folder with the released app's data in it, removed at the end.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            // Short: a socket is made in it.
            let root = std::env::temp_dir().join(format!("lod-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let home = Self(root);
            home.write("lucid-gui.json", "settings");
            home.write("agent_obs.duckdb", "database");
            home.write("agent_obs.duckdb.wal", "its log");
            home.write("plugins/herd/current.json", "add-on");
            home.write("a-store-of-tomorrow.json", "new");
            home.write("lane-runtime/big", "program");
            home.write("run-state.json", "process");
            home.write("GPUCache/index", "chromium");
            home
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.old().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn old(&self) -> PathBuf {
            self.0.join(OLD)
        }

        fn data(&self) -> PathBuf {
            self.0.join("LucidAgentIDE-5329")
        }

        fn has(&self, file: &str) -> Option<String> {
            fs::read_to_string(self.data().join(file)).ok()
        }

        /// The names in this app's folder.
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.data())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const TAKEN: [&str; 6] = [
        "a-store-of-tomorrow.json",
        "agent_obs.duckdb",
        "agent_obs.duckdb.wal",
        "lucid-gui.json",
        DONE,
        "plugins",
    ];

    #[test]
    fn the_first_start_copies_the_users_data_and_later_ones_nothing() {
        let home = Home::new("first");
        assert_eq!(take_over(&home.data()), Ok(true));
        assert_eq!(home.names(), TAKEN);
        assert_eq!(
            home.has("plugins/herd/current.json").as_deref(),
            Some("add-on")
        );
        // The two apps go their own ways from here.
        home.write("lucid-gui.json", "changed in the old app");
        assert_eq!(take_over(&home.data()), Ok(false));
        assert_eq!(home.has("lucid-gui.json").as_deref(), Some("settings"));
        fs::write(home.data().join("agent_obs.duckdb"), "changed in the new").unwrap();
        assert_eq!(
            fs::read_to_string(home.old().join("agent_obs.duckdb")).unwrap(),
            "database"
        );
    }

    #[test]
    fn a_folder_that_was_used_before_is_not_mixed_with_the_old_data() {
        for used in USED {
            let home = Home::new("used");
            fs::create_dir_all(home.data()).unwrap();
            fs::write(home.data().join(used), "own").unwrap();
            assert_eq!(take_over(&home.data()), Ok(false));
            assert_eq!(home.names().len(), 2, "only {used} and the mark");
            assert_eq!(home.has(used).as_deref(), Some("own"));
        }
    }

    #[test]
    fn without_the_old_app_there_is_nothing_to_copy() {
        let home = Home::new("none");
        fs::remove_dir_all(home.old()).unwrap();
        assert_eq!(take_over(&home.data()), Ok(false));
        assert_eq!(home.names(), [DONE]);
    }

    #[test]
    fn a_copy_that_was_cut_off_is_finished_by_the_next_start() {
        // While it copied: what is there is made anew.
        let home = Home::new("cut");
        fs::create_dir_all(home.data().join(PART).join("half")).unwrap();
        assert_eq!(take_over(&home.data()), Ok(true));
        assert_eq!(home.names(), TAKEN);

        // While it moved the files to their place: the rest follows, also when the old app is gone.
        let home = Home::new("moved");
        let whole = home.data().join(WHOLE);
        fs::create_dir_all(&whole).unwrap();
        fs::write(home.data().join("lucid-gui.json"), "settings").unwrap();
        fs::write(whole.join("agent_obs.duckdb"), "database").unwrap();
        fs::remove_dir_all(home.old()).unwrap();
        assert_eq!(take_over(&home.data()), Ok(true));
        assert_eq!(home.names(), ["agent_obs.duckdb", "lucid-gui.json", DONE]);
    }

    /// While the released app is open nothing is copied; when it is closed, the next start copies.
    #[test]
    fn an_open_old_app_stops_the_first_start_only() {
        let home = Home::new("open");
        #[cfg(unix)]
        let open = {
            let socket = home.0.join("s");
            std::os::unix::fs::symlink(&socket, home.old().join("SingletonSocket")).unwrap();
            std::os::unix::net::UnixListener::bind(&socket).unwrap()
        };
        #[cfg(windows)]
        let open = {
            use std::os::windows::fs::OpenOptionsExt as _;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(home.old().join("lockfile"))
                .unwrap()
        };
        let why = take_over(&home.data()).unwrap_err();
        assert!(why.starts_with("Quit the installed Lucid Agent"), "{why}");
        assert!(!home.data().exists(), "nothing was written");
        drop(open);
        // The link or file of an app that crashed stays, and does not count.
        assert_eq!(take_over(&home.data()), Ok(true));
        assert_eq!(home.names(), TAKEN);
    }

    #[cfg(unix)]
    #[test]
    fn modes_and_links_are_kept_and_folders_are_the_users_alone() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let home = Home::new("modes");
        let settings = home.old().join("lucid-gui.json");
        fs::set_permissions(settings, fs::Permissions::from_mode(0o600)).unwrap();
        symlink("current.json", home.old().join("plugins/herd/link")).unwrap();
        assert_eq!(take_over(&home.data()), Ok(true));
        let mode = |f: &str| {
            fs::metadata(home.data().join(f))
                .unwrap()
                .permissions()
                .mode()
        };
        assert_eq!(mode("lucid-gui.json") & 0o777, 0o600);
        assert_eq!(mode("plugins") & 0o777, 0o700);
        assert_eq!(
            fs::read_link(home.data().join("plugins/herd/link")).unwrap(),
            Path::new("current.json")
        );
    }

    /// A file in the way of the copy: the app says so and does not start, and the old folder is as it was.
    #[test]
    fn a_copy_that_fails_stops_the_start_and_is_tried_again() {
        let home = Home::new("fail");
        fs::write(home.data(), "a file where the folder should be").unwrap();
        let why = take_over(&home.data()).unwrap_err();
        assert!(why.contains(DONE) && why.contains(OLD), "{why}");
        fs::remove_file(home.data()).unwrap();
        assert_eq!(take_over(&home.data()), Ok(true));
        assert_eq!(home.names(), TAKEN);
    }
}
