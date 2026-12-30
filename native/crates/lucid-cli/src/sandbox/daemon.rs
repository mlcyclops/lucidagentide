// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp's daemon folders (`ompDaemonFolders`, `ompDaemonElsewhere` and `prepareOmpDaemon` of `harness/runs/sandbox_exec.ts`).
//!
//! omp runs named services, language servers, tool servers and its browser in a daemon it finds through
//! folders below its own roots, or in a folder a variable names. A contained session has a daemon of its own:
//! the sandbox hides the folders of its list ([`Daemons::covered`]), refuses a start where a variable puts the
//! daemon outside them ([`Daemons::elsewhere`]), and the launcher makes what the session needs before the start
//! ([`Daemons::prepare`]).

use std::collections::hash_map::RandomState;
use std::fs::DirBuilder;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use lucid_base::processes::pid_alive;

use super::folders::{basename, join, real_place, unique};
use crate::repo::Env;
use crate::start_folder::{Vars, env_file, named, users_env_files};

/// How long the folder of a session that has ended stays (macOS).
const KEPT: Duration = Duration::from_hours(7 * 24);

/// The variable `name` of `env`, when it is set and not empty.
fn set<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

/// The names of the folders under `<root>/profiles`, sorted by code point.
fn profiles(root: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(join(&[root, "profiles"])) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// The user's env files, then the two of each omp folder of his and of its profiles (`ompValues`).
fn env_files(env: &Env, home: &str) -> Vec<Vars> {
    let mut files = users_env_files(env, home).to_vec();
    let roots = values(env, &files, &["PI_CONFIG_DIR", "OMP_CONFIG_DIR"]);
    let roots = roots.iter().map(|dir| join(&[home, dir]));
    for root in unique([join(&[home, ".omp"])].into_iter().chain(roots)) {
        let below = profiles(&root)
            .into_iter()
            .map(|p| join(&[&root, "profiles", &p]));
        let dirs: Vec<String> = [root.clone()].into_iter().chain(below).collect();
        for dir in dirs {
            for file in ["agent/.env", ".env"] {
                files.push(env_file(&join(&[&dir, file]), env));
            }
        }
    }
    files
}

/// Every value `env` and `files` give the variables `names`: all of them count, not the first one, since each
/// omp of the user's may have another. In one source the names are in order.
fn values(env: &Env, files: &[Vars], names: &[&str]) -> Vec<String> {
    let given = names.iter().filter_map(|name| set(env, name));
    let in_files = files
        .iter()
        .flat_map(|file| names.iter().filter_map(|name| named(file, name)));
    unique(given.chain(in_files).map(str::to_owned))
}

/// Which backend keeps a session from the user's daemon folders. Each has one list of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the two backends that cover folders"
)]
pub enum Cover {
    /// Linux bubblewrap.
    Bwrap,
    /// macOS Seatbelt.
    Seatbelt,
}

/// What a start knows about omp's daemons, read once from the disk, the environment and the user's env files.
/// The default knows nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Daemons {
    home: String,
    /// The run folders of each of omp's roots and of their profiles.
    folders: Vec<String>,
    /// What `OMP_DAEMON_DIR` and `PI_DAEMON_DIR` name, in every source.
    told: Vec<String>,
}

impl Daemons {
    /// Reads the roots omp has in the home folder `home` and in its state folders, those of their profiles and
    /// the folders a variable names. A variable in `env` or in one of the user's env files counts.
    #[must_use]
    pub fn find(env: &Env, home: &str) -> Self {
        let files = env_files(env, home);
        Self {
            home: home.to_owned(),
            folders: run_folders(env, home, &files),
            told: values(env, &files, &["OMP_DAEMON_DIR", "PI_DAEMON_DIR"]),
        }
    }

    /// The one list of folders the backend `by` keeps a session from (`ompDaemonFolders`): the covers, the
    /// parents kept in place, what [`Daemons::prepare`] makes and both refusals read it. Seatbelt: the
    /// `run/daemons` folders aside, and the folder that holds every session's own.
    #[must_use]
    pub fn covered(&self, by: Cover) -> Vec<String> {
        match by {
            Cover::Bwrap => self.folders.clone(),
            Cover::Seatbelt if self.home.is_empty() => Vec::new(),
            Cover::Seatbelt => self
                .folders
                .iter()
                .filter(|f| !f.ends_with("/run/daemons"))
                .cloned()
                .chain([join(&[&self.home, ".omp/run/contained"])])
                .collect(),
        }
    }

    /// The first folder a variable names that `by` does not keep the session from (`ompDaemonElsewhere`): one
    /// that is relative, or lies in no folder of [`Daemons::covered`].
    #[must_use]
    pub fn elsewhere(&self, by: Cover) -> Option<String> {
        if self.told.is_empty() {
            return None;
        }
        let kept: Vec<String> = self.covered(by).iter().map(|f| real_place(f)).collect();
        let outside = |dir: &&String| {
            // omp folds `..` in the text before it asks the disk, where a link would lead elsewhere.
            let real = real_place(&join(&[dir.as_str()]));
            !dir.starts_with('/') || !kept.iter().any(|f| Path::new(&real).starts_with(f))
        };
        self.told.iter().find(outside).cloned()
    }

    /// What a contained start needs on disk (`prepareOmpDaemon`), made by the launcher before the start: every
    /// folder of [`Daemons::covered`], so that the sandbox can mount over it or deny it.
    ///
    /// [`Cover::Bwrap`]: `None`. [`Cover::Seatbelt`]: a new folder for this session in
    /// `<home>/.omp/run/contained`, by its real path, or `None` when it cannot be made; the old folders of
    /// ended sessions go.
    #[must_use = "the folder of the session's own daemon, where the backend has one"]
    pub fn prepare(&self, by: Cover) -> Option<String> {
        for folder in self.covered(by).iter().filter(|f| in_its_place(f)) {
            // A folder that cannot be made stops the start before or at its mount.
            let _ = private().recursive(true).create(folder);
        }
        match by {
            Cover::Seatbelt if !self.home.is_empty() => {
                let all = join(&[&self.home, ".omp/run/contained"]);
                // Through a link nothing is made or removed: the start is refused.
                in_its_place(&all)
                    .then(|| session_folder(&all).ok())
                    .flatten()
            }
            Cover::Seatbelt | Cover::Bwrap => None,
        }
    }
}

/// The run folders of each of omp's folders in the home folder `home` and of its state folders, and those of
/// their profiles.
fn run_folders(env: &Env, home: &str, files: &[Vars]) -> Vec<String> {
    let below_home = values(env, files, &["PI_CONFIG_DIR", "OMP_CONFIG_DIR"]);
    let below_home = below_home.iter().map(|dir| join(&[home, dir]));
    // omp takes a state folder once its `omp` folder is there.
    let state = values(env, files, &["XDG_STATE_HOME"]);
    let state = state
        .iter()
        .filter(|dir| dir.starts_with('/'))
        .map(|dir| join(&[dir, "omp"]))
        .chain([join(&[home, ".local/state/omp"])])
        .filter(|dir| Path::new(dir).exists());
    let roots = unique(
        [join(&[home, ".omp"])]
            .into_iter()
            .chain(below_home)
            .chain(state),
    );
    let mut all = Vec::new();
    for root in roots {
        for name in ["run/daemon", "run/daemons", "run/collab-hosts"] {
            all.push(join(&[&root, name]));
        }
        for profile in profiles(&root) {
            all.push(join(&[&root, "profiles", &profile, "run/daemons"]));
        }
    }
    all
}

/// Whether the daemon folder `folder` ends in a folder of its own name, and not through a link on another one: a
/// cover, and a folder made, would lie there.
pub(crate) fn in_its_place(folder: &str) -> bool {
    Path::new(&real_place(folder)).ends_with(Path::new("run").join(basename(folder)))
}

/// Makes folders for this user only.
fn private() -> DirBuilder {
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets a mode"))]
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// A new folder `<pid>-<random>` in `all`, by its real path, after the old ones of ended processes are gone.
fn session_folder(all: &str) -> io::Result<String> {
    private().recursive(true).create(all)?;
    sweep(all);
    let random = RandomState::new().build_hasher().finish() & u64::from(u32::MAX);
    let own = join(&[all, &format!("{}-{random:08x}", std::process::id())]);
    private().create(&own)?;
    std::fs::canonicalize(own)?
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}

/// Removes each `<pid>-...` of `all` whose process has ended and that is over [`KEPT`] old. What cannot be
/// read or removed stays.
fn sweep(all: &str) {
    let Ok(entries) = std::fs::read_dir(all) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid = name
            .to_str()
            .and_then(|n| n.split_once('-'))
            .and_then(|(pid, _)| pid.parse::<u32>().ok());
        let Some(pid) = pid else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let old = meta
            .modified()
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|age| age > KEPT);
        if old && !pid_alive(i64::from(pid)) {
            let _ = if meta.is_dir() {
                std::fs::remove_dir_all(entry.path())
            } else {
                std::fs::remove_file(entry.path())
            };
        }
    }
}
