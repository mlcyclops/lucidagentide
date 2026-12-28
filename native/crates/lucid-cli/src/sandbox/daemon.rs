// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp's daemon folders (`ompDaemonFolders` and `prepareOmpDaemon` of `harness/runs/sandbox_exec.ts`).
//!
//! omp runs named services, language servers, tool servers and its browser in a daemon it finds through
//! folders below its own roots, or in a folder a variable names. A contained session has a daemon of its own:
//! the sandbox hides the folders below omp's roots ([`folders`]) and the token of a daemon a variable names
//! ([`tokens`]), and the launcher makes what the session needs before the start ([`prepare`]).

use std::collections::hash_map::RandomState;
use std::fs::DirBuilder;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use lucid_base::processes::pid_alive;

use super::folders::{join, real_place, unique};
use crate::repo::Env;
use crate::start_folder::{named, users_env_files};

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

/// The folders omp finds a daemon through below its own roots in the home folder `home`
/// (`ompDaemonFolders`): the run folders of each root and of its profiles. They depend on nothing a variable
/// or an env file says.
pub fn folders(home: &str) -> Vec<String> {
    let mut roots = vec![join(&[home, ".omp"])];
    // omp takes a state folder once its `omp` folder is there.
    let state = join(&[home, ".local/state/omp"]);
    if Path::new(&state).exists() {
        roots.push(state);
    }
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

/// The token files of the daemons that a variable can name (`ompDaemonTokens`), in `env` or in one of the
/// user's env files: every value counts. A token inside one of [`folders`] is left out, the folder covers it,
/// and so is a link to a file of another name: the cover would lie on that file.
pub fn tokens(env: &Env, home: &str) -> Vec<String> {
    let files = users_env_files(env, home);
    let values = |names: &[&str]| {
        let given = names.iter().filter_map(|name| set(env, name));
        let in_files = files
            .iter()
            .flat_map(|file| names.iter().filter_map(|name| named(file, name)));
        unique(given.chain(in_files).map(str::to_owned))
    };
    let below_home = values(&["PI_CONFIG_DIR", "OMP_CONFIG_DIR"]);
    let below_home = below_home
        .iter()
        .map(|dir| join(&[home, dir, "run/daemon/token"]));
    let state = values(&["XDG_STATE_HOME"]);
    let state = state
        .iter()
        .filter(|dir| dir.starts_with('/'))
        .map(|dir| join(&[dir, "omp/run/daemon/token"]));
    let told = values(&["OMP_DAEMON_DIR", "PI_DAEMON_DIR"]);
    let told = told
        .iter()
        .filter(|dir| dir.starts_with('/'))
        .map(|dir| join(&[dir, "token"]));
    let covered: Vec<String> = folders(home).iter().map(|f| real_place(f)).collect();
    let mut all = unique(below_home.chain(state).chain(told));
    all.retain(|token| {
        let real = real_place(token);
        let real = Path::new(&real);
        real.ends_with("token") && !covered.iter().any(|f| real.starts_with(f))
    });
    all
}

/// The folders of [`folders`] that Seatbelt denies: all but the `run/daemons` ones.
pub(super) fn denied(folders: &[String]) -> impl Iterator<Item = &String> {
    folders.iter().filter(|f| !f.ends_with("/run/daemons"))
}

/// What a contained start needs on disk (`prepareOmpDaemon`), made by the launcher before the start.
///
/// `linux`: every folder of [`folders`], so that the sandbox can mount over it; `None`. `darwin`: every folder
/// Seatbelt denies, then a new folder for this session in `<home>/.omp/run/contained`, by its real path, or
/// `None` when it cannot be made; the old folders of ended sessions go. Any other platform: nothing.
pub fn prepare(home: &str, platform: &str) -> Option<String> {
    // A folder that cannot be made fails a bubblewrap start at its mount.
    let make = |folder: &String| {
        let _ = private().recursive(true).create(folder);
    };
    match platform {
        "linux" => {
            folders(home).iter().for_each(make);
            None
        }
        "darwin" => {
            denied(&folders(home)).for_each(make);
            session_folder(&join(&[home, ".omp/run/contained"])).ok()
        }
        _ => None,
    }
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
