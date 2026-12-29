// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The report's own copy of a repository's remote (port of `desktop/report_copy.ts`).
//!
//! A report never writes into the user's repository. It fetches into a bare repository LUCID keeps
//! per report repository, `report-copies/<hash>.git` in the engine's data folder (LUCID's own folder
//! for an engine that has none), 0700, its config written by LUCID before every fetch:
//!
//! - **address**: written into the copy's config for the fetch (it can hold a login). The caller
//!   checks that it is https or ssh (`remoteAddress`). A redirect is not followed.
//! - **settings**: the user's own login helpers, http and ssh settings as git finds them for the
//!   user's folder (`user_settings`), never the repository's. In the copy's config for the fetch
//!   only. Each copy's config is its plain format at the engine's start
//!   (`ReportCopies::clean_copies`).
//! - **refspec**: fixed here: every remote branch into `refs/remotes/origin/*`, no tags, no
//!   `FETCH_HEAD`, no maintenance.
//! - **objects**: the user's `objects` folder is read as an alternate, and the user's branch tips are
//!   offered to the server, so only new objects are downloaded. Not for a partial clone, which lacks
//!   objects itself.
//! - **ssh**: the user's command, with the options that tell it not to ask (`OwnGitOptions.network`).
//! - **use**: one user at a time per copy, in this process and in every other one on the folder: a
//!   group lock in the copies' folder, named by the copy's hash (`ReportCopies::with_copy`). The
//!   clean-ups leave a copy whose lock is not free.
//!
//! Each report removes the copies whose repository left the report list and those not used for 30
//! days (`ReportCopies::prune_copies`). A copy is made again when it has collected more than 50
//! packs. The user's `git gc` can drop an object only the user's folder held; a fetch that then fails
//! for a missing object makes the copy again, once.
//!
//! The engine makes a `ReportCopies` only for a `reports` group it owns: nothing here asks who the
//! owner is. The calls block; run them off the UI thread.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::{err_code, write_atomic};
use lucid_base::common_lock::{FileLock, group_lock_no_link};
use sha2::{Digest, Sha256};

use crate::agent_folder::real_path;
use crate::fsread::{open_itself, read_text};
use crate::host_git::{HostGit, HostGitOptions, HostGitResult, OwnGitOptions};
use crate::repo_fs::{GitConfigEntry, RepoOrigin, resolve};

/// How long a copy stays unused before [`ReportCopies::prune_copies`] removes it.
pub const COPY_MAX_IDLE: Duration = Duration::from_hours(30 * 24);
/// How long after its date a config that is not clean can still belong to a running fetch.
pub const CLEAN_BUSY: Duration = Duration::from_secs(60);
/// How long a report waits for a copy another process uses.
pub const COPY_WAIT: Duration = Duration::from_secs(60);
/// Every fetch that brings something adds a pack.
const MAX_PACKS: usize = 50;
const EMPTY_NAME: &str = "empty.git";
/// The largest `shallow` file read.
const MAX_SHALLOW: u64 = 64 * 1024 * 1024;

/// How a repository names its objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two formats git has")]
pub enum ObjectFormat {
    /// SHA-1.
    Sha1,
    /// SHA-256.
    Sha256,
}

impl ObjectFormat {
    /// The format of the repository `origin` was read from.
    pub fn of(origin: &RepoOrigin) -> Self {
        if origin.sha256 {
            Self::Sha256
        } else {
            Self::Sha1
        }
    }
}

/// The copy's folder name for the repository at `repo`: one per real path and object format.
pub fn copy_name(repo: &str, format: ObjectFormat) -> String {
    // A folder that is gone keeps its spelling: it is all there is.
    let real = fs::metadata(repo)
        .and_then(|_| real_path(repo))
        .unwrap_or_else(|_| repo.to_owned());
    let kind = match format {
        ObjectFormat::Sha1 => "sha1",
        ObjectFormat::Sha256 => "sha256",
    };
    let digest = Sha256::digest(format!("{kind}\0{real}").as_bytes());
    let mut name = String::with_capacity(68);
    for byte in digest {
        // Writing to a String cannot fail.
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".git");
    name
}

fn is_copy_name(name: &str) -> bool {
    name.strip_suffix(".git").is_some_and(|hash| {
        hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Logins, http and ssh settings, and the user's object checks with the exceptions they made
/// (`fetch.fsck.*`).
fn wanted(key: &str, section: &str, name: &str) -> bool {
    if matches!(section, "credential" | "http" | "ssh" | "url") {
        return name != "followredirects";
    }
    matches!(
        key,
        "core.sshcommand" | "transfer.fsckobjects" | "fetch.fsckobjects"
    ) || key
        .strip_prefix("fetch.fsck.")
        .is_some_and(|rest| !rest.is_empty())
}

/// The user's own (global and system) settings a fetch and its address need, as git finds them for
/// the folder `repo`: an included file, also one for this folder or this origin only, counts. `None`
/// when git gave no answer or not all of it: the caller does not fetch then.
pub fn user_settings(git: &HostGit, repo: &Path, timeout: Duration) -> Option<Vec<GitConfigEntry>> {
    let options = HostGitOptions {
        timeout,
        top: true,
        ..HostGitOptions::default()
    };
    let args = ["config", "--show-scope", "--includes", "--list", "-z"];
    let ran = git.run(repo, &args, &options);
    if !ran.ok || ran.capped {
        return None;
    }
    let mut out = Vec::new();
    let mut fields = ran.out.split('\0');
    // Scope, then key and value parted by a line break; the text ends with an empty field.
    while let (Some(scope), Some(text)) = (fields.next(), fields.next()) {
        if scope != "global" && scope != "system" {
            continue;
        }
        let (key, value) = match text.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (text, None),
        };
        let Some((section, rest)) = key.split_once('.') else {
            continue;
        };
        let (sub, name) = match rest.rsplit_once('.') {
            Some((sub, name)) => (Some(sub), name),
            None => (None, rest),
        };
        if wanted(key, section, name) {
            out.push(GitConfigEntry {
                section: section.to_owned(),
                sub: sub.map(str::to_owned),
                name: name.to_owned(),
                value: value.map(str::to_owned),
            });
        }
    }
    Some(out)
}

fn quoted(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!("\"{escaped}\"")
}

/// Appends one section with its one setting for each entry.
fn push_settings(text: &mut String, entries: &[GitConfigEntry]) {
    for e in entries {
        text.push('[');
        text.push_str(&e.section);
        if let Some(sub) = &e.sub {
            text.push(' ');
            text.push_str(&quoted(sub));
        }
        text.push_str("]\n\t");
        text.push_str(&e.name);
        if let Some(value) = &e.value {
            text.push_str(" = ");
            text.push_str(&quoted(value));
        }
        text.push('\n');
    }
}

const fn format_text(format: ObjectFormat) -> &'static str {
    match format {
        ObjectFormat::Sha1 => {
            "[core]\n\trepositoryformatversion = 0\n\tbare = true\n\tlogallrefupdates = false\n"
        }
        ObjectFormat::Sha256 => {
            "[core]\n\trepositoryformatversion = 1\n\tbare = true\n\tlogallrefupdates = false\n[extensions]\n\tobjectformat = sha256\n"
        }
    }
}

/// What stands at `p` itself is a folder, never what a link there leads to.
fn is_folder(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// The lock of the copy `name` kept in `folder`, or `None` when another has it for all of `wait`.
/// Its file stays: a lock file is never deleted. An agent can write `~/.omp`, so a lock path that is
/// a link is refused.
fn lock_copy(folder: &Path, name: &str, wait: Duration) -> io::Result<Option<FileLock>> {
    group_lock_no_link(folder, name.strip_suffix(".git").unwrap_or(name), wait)
}

/// Removes what is at `p`, a link as a link. Nothing there is not an error.
fn remove_all(p: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        // Windows takes a link to a folder away as a folder.
        #[cfg(windows)]
        Ok(m) if std::os::windows::fs::FileTypeExt::is_symlink_dir(&m.file_type()) => {
            fs::remove_dir(p)
        }
        Ok(_) => fs::remove_file(p),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn private_folder(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    if !is_folder(dir) {
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        return Err(io::Error::other(format!("{name} is a link, not a folder")));
    }
    #[cfg(unix)]
    fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The date of a copy's config and its first bytes, more than any [`format_text`] has.
fn head_of(path: &Path) -> io::Result<(Vec<u8>, SystemTime)> {
    let file = open_itself(path)?;
    let modified = file.metadata()?.modified()?;
    let mut head = Vec::new();
    file.take(256).read_to_end(&mut head)?;
    Ok((head, modified))
}

fn log_failure(what: &str, e: &io::Error) {
    #[expect(
        clippy::print_stderr,
        reason = "the engine's log, as the TypeScript console.error"
    )]
    {
        eprintln!(
            "[report] could not {what}: {}",
            err_code(e).unwrap_or("unknown error")
        );
    }
}

/// What git says when the copy itself cannot be used: an object its branches need is gone, or a lock
/// an interrupted fetch left. A `remote:` line is the server's text, not git's.
fn is_broken_copy(err: &str) -> bool {
    const SIGNS: [&str; 9] = [
        "bad object",
        "did not send all necessary objects",
        "unable to read",
        "missing blob",
        "missing tree",
        "missing commit",
        "missing object",
        "invalid sha1 pointer",
        ".lock': file exists",
    ];
    err.split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .filter(|line| !line.starts_with("remote:"))
        .map(str::to_ascii_lowercase)
        .any(|line| SIGNS.iter().any(|sign| line.contains(sign)))
}

/// One fetch into a copy. `Debug` prints neither the address nor the tips.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every input")]
pub struct Fetch<'a> {
    /// The copy's folder, from [`ReportCopies::with_copy`].
    pub dir: &'a Path,
    /// The user's repository.
    pub origin: &'a RepoOrigin,
    /// What is fetched from; it can hold a login.
    pub address: &'a str,
    /// The user's settings ([`user_settings`]).
    pub user: &'a [GitConfigEntry],
    /// The commits of the user's branches.
    pub tips: &'a [String],
    /// When git is stopped.
    pub timeout: Duration,
}

impl fmt::Debug for Fetch<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fetch")
            .field("dir", &self.dir)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct Shared {
    /// The copies in use, each with the turn its users take. An entry goes with its last user.
    busy: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// This process has made the empty repository.
    made_empty: Mutex<bool>,
}

/// A place in the queue of one copy; the last one to leave removes the entry.
struct Turn<'a> {
    shared: &'a Shared,
    name: &'a str,
    slot: Option<Arc<Mutex<()>>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut busy = self
            .shared
            .busy
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.slot = None;
        if busy
            .get(self.name)
            .is_some_and(|s| Arc::strong_count(s) == 1)
        {
            busy.remove(self.name);
        }
    }
}

/// The copies one engine keeps. Clones share the queue of each copy.
#[derive(Debug, Clone)]
pub struct ReportCopies {
    dir: PathBuf,
    old: PathBuf,
    shared: Arc<Shared>,
}

impl ReportCopies {
    /// The copies of an engine with the data folder `data_root` (`engine_data_root`), whose own
    /// folder is `personal_base` (`LUCID_PERSONAL_DIR`, else `~/.omp`).
    pub fn new(data_root: Option<&Path>, personal_base: &Path) -> Self {
        let in_folder = |base: &Path| resolve(&base.join("report-copies"), "");
        Self {
            dir: in_folder(data_root.unwrap_or(personal_base)),
            old: in_folder(personal_base),
            shared: Arc::default(),
        }
    }

    /// The folder the copies are kept in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The names in the copies' folder; none when there is no such folder or it is a link.
    fn copy_names(&self) -> Vec<String> {
        if !is_folder(&self.dir) {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| is_copy_name(n))
            .collect()
    }

    /// Runs `work` on the copy `name` unless it is in use, here or in another process; nobody starts
    /// using it meanwhile. `true` when another holds its lock: that one can end at any time.
    fn idle(&self, name: &str, work: impl FnOnce(&Path)) -> io::Result<bool> {
        let busy = self
            .shared
            .busy
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if busy.contains_key(name) {
            return Ok(false);
        }
        let Some(_held) = lock_copy(&self.dir, name, Duration::ZERO)? else {
            return Ok(true);
        };
        work(&self.dir.join(name));
        Ok(false)
    }

    /// Runs `work` on the copy named `name` after any earlier work on it: two reports never write one
    /// copy at once. `work` is the fetch and whatever reads the copy after it. A copy another process
    /// uses is waited for `wait` long ([`COPY_WAIT`]).
    ///
    /// # Errors
    ///
    /// The copies' folder cannot be made, or the copy's lock is not to be had; `work` did not run.
    pub fn with_copy<T>(
        &self,
        name: &str,
        wait: Duration,
        work: impl FnOnce(&Path) -> T,
    ) -> io::Result<T> {
        let slot = Arc::clone(
            self.shared
                .busy
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(name.to_owned())
                .or_default(),
        );
        let turn = Turn {
            shared: &self.shared,
            name,
            slot: Some(slot),
        };
        // The lock guards no data: work that panicked leaves nothing to distrust.
        let _mine = turn
            .slot
            .as_ref()
            .map(|s| s.lock().unwrap_or_else(PoisonError::into_inner));
        private_folder(&self.dir)?;
        let Some(_held) = lock_copy(&self.dir, name, wait)? else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another LUCID is using it",
            ));
        };
        Ok(work(&self.dir.join(name)))
    }

    /// Makes (or completes) a bare repository at `dir`, and writes its config: the format, and `more`.
    fn make_bare(
        &self,
        dir: &Path,
        format: ObjectFormat,
        more: &[GitConfigEntry],
    ) -> io::Result<()> {
        private_folder(&self.dir)?;
        private_folder(dir)?;
        for sub in ["objects", "refs"] {
            fs::create_dir_all(dir.join(sub))?;
        }
        let head = dir.join("HEAD");
        if !head.exists() {
            // Renamed into place: git of another process never finds it half written, also when two first starts
            // make the empty repository, which no lock guards. `fs::write` gives the access rights the TypeScript's
            // file has.
            let tag = RandomState::new().build_hasher().finish();
            let new = dir.join(format!("HEAD.{tag:016x}"));
            fs::write(&new, "ref: refs/heads/none\n")?;
            fs::rename(&new, &head).inspect_err(|_| {
                let _ = fs::remove_file(&new);
            })?;
        }
        let mut config = format_text(format).to_owned();
        push_settings(&mut config, more);
        write_atomic(&dir.join("config"), config.as_bytes())?;
        Ok(())
    }

    /// The engine's start: each copy's config is its plain format. A config younger than `busy`
    /// ([`CLEAN_BUSY`]) can belong to a fetch of another engine on this data folder, and a copy whose
    /// lock another holds is in one: both are left as they are, the answer is then true, and the
    /// caller looks again after that time. A clean config is not touched: its date is the copy's last
    /// use. Only regular files in a copy's own folder are read or written, and none is waited for. A
    /// copy that cannot be cleaned is logged.
    pub fn clean_copies(&self, busy: Duration) -> bool {
        let mut again = false;
        for name in self.copy_names() {
            let failed = |e: &io::Error| log_failure(&format!("clean the copy {name}"), e);
            let looked = self.idle(&name, |dir| {
                if is_folder(dir) {
                    match clean_copy(dir, busy) {
                        Ok(young) => again |= young,
                        Err(e) => failed(&e),
                    }
                }
            });
            match looked {
                Ok(held) => again |= held,
                Err(e) => failed(&e),
            }
        }
        again
    }

    /// The engine's start: copies are kept in the engine's data folder, so the ones in LUCID's own
    /// folder are removed, unless the two are one folder by their real paths. A link is removed as a
    /// link, anything that is not a copy stays, and so does a copy another process uses. What cannot
    /// be removed is logged.
    pub fn remove_old_copies(&self) {
        let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        if !is_folder(&self.old) || real(&self.old) == real(&self.dir) {
            return;
        }
        // Without the folder of the lock files no process has kept a copy there under a lock.
        let locked = is_folder(&self.old.join("locks"));
        let removed = || -> io::Result<()> {
            for entry in fs::read_dir(&self.old)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if name == EMPTY_NAME {
                    remove_all(&entry.path())?;
                } else if is_copy_name(name) {
                    let held = if locked {
                        match lock_copy(&self.old, name, Duration::ZERO) {
                            Ok(Some(lock)) => Some(lock),
                            Ok(None) => continue,
                            // The other copies still go.
                            Err(e) => {
                                log_failure(&format!("remove the old copy {name}"), &e);
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    remove_all(&entry.path())?;
                    drop(held);
                }
            }
            fs::remove_dir(&self.old)
        };
        if let Err(e) = removed()
            && e.kind() != io::ErrorKind::DirectoryNotEmpty
        {
            log_failure("remove the old copies", &e);
        }
    }

    /// A bare repository with nothing in it: git reads another repository's commits through it (as
    /// an alternate) without reading that repository's config.
    ///
    /// # Errors
    ///
    /// The repository cannot be made.
    pub fn empty_repo(&self) -> io::Result<PathBuf> {
        let dir = self.dir.join(EMPTY_NAME);
        let mut made = self
            .shared
            .made_empty
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !*made || !dir.join("config").exists() {
            self.make_bare(&dir, ObjectFormat::Sha1, &[])?;
            *made = true;
        }
        Ok(dir)
    }

    /// Removes the copies whose name is not in `keep` and those unused for [`COPY_MAX_IDLE`] at
    /// `now`. One in use, here or in another process, stays.
    pub fn prune_copies(&self, keep: &HashSet<String>, now: SystemTime) {
        for name in self.copy_names() {
            // A copy whose lock cannot be asked for stays for the next report.
            let _ = self.idle(&name, |dir| {
                // The epoch for a link, or a copy that was never finished.
                let used = Some(dir)
                    .filter(|d| is_folder(d))
                    .and_then(|d| fs::symlink_metadata(d.join("config")).ok())
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(UNIX_EPOCH);
                let idle = now.duration_since(used).unwrap_or_default();
                if !keep.contains(&name) || idle > COPY_MAX_IDLE {
                    // In use on Windows: the next report removes it.
                    let _ = remove_all(dir);
                }
            });
        }
    }

    /// Fetches every branch of the address into the copy. The login and the settings are in the
    /// copy's config only while this runs.
    ///
    /// # Errors
    ///
    /// The copy cannot be made or written. What git answered, a failed fetch included, is the `Ok`
    /// value.
    pub fn fetch_copy(&self, git: &HostGit, fetch: &Fetch<'_>) -> io::Result<HostGitResult> {
        let Fetch { dir, origin, .. } = *fetch;
        private_folder(&self.dir)?;
        let packs = fs::read_dir(dir.join("objects").join("pack")).map_or(0, |entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().ends_with(".pack"))
                .count()
        });
        if packs > MAX_PACKS {
            remove_all(dir)?;
        }
        let tried = self.fetch_once(git, fetch).and_then(|first| {
            if first.ok || !is_broken_copy(&first.err) {
                return Ok(first);
            }
            remove_all(dir)?;
            self.fetch_once(git, fetch)
        });
        // The login and the settings do not stay.
        self.make_bare(dir, ObjectFormat::of(origin), &[])?;
        tried
    }

    fn fetch_once(&self, git: &HostGit, fetch: &Fetch<'_>) -> io::Result<HostGitResult> {
        let Fetch {
            dir,
            origin,
            address,
            user,
            tips,
            timeout,
        } = *fetch;
        let remote = |name: &str, value: &str| GitConfigEntry {
            section: "remote".into(),
            sub: Some("origin".into()),
            name: name.into(),
            value: Some(value.into()),
        };
        // The address has the user's insteadOf applied already, and git applies it once.
        let settings: Vec<GitConfigEntry> = user
            .iter()
            .filter(|e| e.section != "url" && e.section != "core")
            .cloned()
            .chain([remote("url", address), remote("followRemoteHEAD", "never")])
            .collect();
        let ssh = user
            .iter()
            .rfind(|e| e.section == "core")
            .and_then(|e| e.value.as_deref())
            .unwrap_or("");
        let objects = (!origin.partial).then(|| origin.common.join("objects"));
        self.make_bare(dir, ObjectFormat::of(origin), &settings)?;
        // A shallow clone's history ends at the commits its `shallow` file names; the copy reads the
        // same objects.
        let shallow = objects
            .as_ref()
            .and_then(|_| read_text(&origin.common.join("shallow"), MAX_SHALLOW).ok())
            .filter(|text| is_shallow_list(text));
        match shallow {
            Some(text) => {
                write_atomic(&dir.join("shallow"), text.as_bytes())?;
            }
            None => remove_all(&dir.join("shallow"))?,
        }
        let tips_file = dir.join("tips");
        let offered: String = if objects.is_some() {
            tips.iter().flat_map(|t| [t.as_str(), "\n"]).collect()
        } else {
            String::new()
        };
        write_atomic(&tips_file, offered.as_bytes())?;
        let tips_path = tips_file.to_string_lossy().replace('\\', "/");
        let args = [
            // git asks an alternate for its branch tips by running a command there. This one prints
            // the tips read already, so git never starts in the user's repository.
            "-c",
            "core.alternateRefsCommand=cat \"$LUCID_REPORT_TIPS\" #",
            // Always keep the received pack: unpacking could touch an object file the alternate
            // already has.
            "-c",
            "fetch.unpackLimit=1",
            "-c",
            "transfer.unpackLimit=1",
            "-c",
            "fetch.writeCommitGraph=false",
            "fetch",
            "--quiet",
            "--prune",
            "--no-tags",
            "--no-write-fetch-head",
            "--no-auto-maintenance",
            "--no-recurse-submodules",
            "--end-of-options",
            "origin",
            "+refs/heads/*:refs/remotes/origin/*",
        ];
        let options = OwnGitOptions {
            timeout,
            stdin: None,
            objects: objects.as_deref(),
            network: Some(ssh),
            env: &[("LUCID_REPORT_TIPS", &tips_path)],
        };
        Ok(git.own_git(dir, &args, &options))
    }
}

/// Looks at one copy's config and the temporary files a cut-short write of it leaves. `true` when one
/// is too young to be touched.
fn clean_copy(dir: &Path, busy: Duration) -> io::Result<bool> {
    let mut young = false;
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else { continue };
        let whole = name == "config";
        let cut_short = name
            .strip_prefix("config.")
            .and_then(|rest| rest.strip_suffix(".tmp"));
        if !whole && cut_short.is_none() {
            continue;
        }
        let path = dir.join(name);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let (head, modified) = head_of(&path)?;
        let format = format_text(
            if head.starts_with(format_text(ObjectFormat::Sha256).as_bytes()) {
                ObjectFormat::Sha256
            } else {
                ObjectFormat::Sha1
            },
        );
        if whole && head == format.as_bytes() {
            continue;
        }
        let now = SystemTime::now();
        // A date well after now is no fetch's.
        let age = now
            .duration_since(modified)
            .unwrap_or_else(|later| later.duration());
        if age < busy {
            young = true;
        } else if whole {
            write_atomic(&path, format.as_bytes())?;
        } else {
            remove_all(&path)?;
        }
    }
    Ok(young)
}

/// A `shallow` file as git writes it: one commit id a line.
fn is_shallow_list(text: &str) -> bool {
    !text.is_empty()
        && text.split_inclusive('\n').all(|line| {
            line.strip_suffix('\n').is_some_and(|l| {
                let id = l.strip_suffix('\r').unwrap_or(l);
                (40..=64).contains(&id.len())
                    && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn char_report_copy_a_lock_or_a_missing_object_breaks_a_copy_and_the_server_text_does_not() {
        for err in [
            "fatal: bad object refs/remotes/origin/side",
            "error: Could not read\nfatal: unable to read 0123",
            "fatal: Unable to create '/x/refs/remotes/origin/main.lock': File exists.",
            "remote: ok\rerror: invalid sha1 pointer 0123",
        ] {
            assert!(is_broken_copy(err), "{err}");
        }
        for err in [
            "",
            "remote: fatal: bad object 0123",
            "remote: one\nremote: missing tree",
            "fatal: could not read Username: terminal prompts disabled",
        ] {
            assert!(!is_broken_copy(err), "{err}");
        }
    }

    #[test]
    fn char_report_copy_two_first_starts_never_show_a_half_written_head() {
        const HEAD: &str = "ref: refs/heads/none\n";
        let data = std::env::temp_dir().join(format!("lw-first-{}", std::process::id()));
        let head = data.join("report-copies/empty.git/HEAD");
        // Two instances share nothing, as two processes on one data folder.
        let make = || ReportCopies::new(None, &data).empty_repo().map(drop);
        for round in 0..200 {
            let done = AtomicBool::new(false);
            let half = std::thread::scope(|scope| {
                // What git of the other one can find there.
                let reader = scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        if let Ok(text) = fs::read_to_string(&head)
                            && text != HEAD
                        {
                            return Some(text);
                        }
                    }
                    None
                });
                let second = scope.spawn(make);
                let first = make();
                let second = second.join();
                done.store(true, Ordering::Relaxed);
                first.expect("made");
                second.expect("no panic").expect("made");
                reader.join().expect("no panic")
            });
            assert_eq!(half, None, "round {round}");
            fs::remove_dir_all(&data).expect("it is ours");
        }
    }

    #[test]
    fn char_report_copy_a_shallow_file_is_a_list_of_ids() {
        let id = "0123456789012345678901234567890123456789";
        assert!(is_shallow_list(&format!("{id}\n{id}\r\n")));
        for text in ["", "\n", id, "../x\n", &format!("{id}\nx\n")] {
            assert!(!is_shallow_list(text), "{text:?}");
        }
    }

    #[test]
    fn char_report_copy_a_setting_is_written_quoted() {
        let entry = |sub: Option<&str>, value: Option<&str>| GitConfigEntry {
            section: "http".into(),
            sub: sub.map(str::to_owned),
            name: "extraheader".into(),
            value: value.map(str::to_owned),
        };
        let mut text = String::new();
        push_settings(
            &mut text,
            &[entry(Some("a\"b\\c"), Some("x\n\"y")), entry(None, None)],
        );
        assert_eq!(
            text,
            "[http \"a\\\"b\\\\c\"]\n\textraheader = \"x\\n\\\"y\"\n[http]\n\textraheader\n"
        );
    }
}
