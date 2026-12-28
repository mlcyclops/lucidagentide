// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp's daemon folders (`ompDaemonFolders` and `prepareOmpDaemon` of `harness/runs/sandbox_exec.ts`).
//!
//! omp runs named services, language servers, tool servers and its browser in a daemon it finds through a
//! folder in the home folder. A contained session has a daemon of its own: the sandbox hides the user's
//! folders ([`folders`]), and the launcher makes what the session needs before the start ([`prepare`]).

use std::collections::hash_map::RandomState;
use std::fs::DirBuilder;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use lucid_base::processes::pid_alive;

use super::folders::{join, unique};
use crate::repo::Env;

/// How long the folder of a session that has ended stays (macOS).
const KEPT: Duration = Duration::from_hours(7 * 24);

/// The variable `name` of `env`, when it is set and not empty.
fn set<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

/// The folders omp finds a daemon through, for the home folder `home` and the variables `env`
/// (`ompDaemonFolders`): `run/daemon` and `run/daemons` of each of omp's roots, then `OMP_DAEMON_DIR`.
pub fn folders(env: &Env, home: &str) -> Vec<String> {
    let mut roots = vec![join(&[home, ".omp"])];
    if let Some(dir) = set(env, "PI_CONFIG_DIR") {
        roots.push(join(&[home, dir]));
    }
    // omp takes it once `<state>/omp` is there.
    if let Some(state) = set(env, "XDG_STATE_HOME").filter(|s| s.starts_with('/')) {
        let root = join(&[state, "omp"]);
        if Path::new(&root).exists() {
            roots.push(root);
        }
    }
    let own = set(env, "OMP_DAEMON_DIR")
        .filter(|d| d.starts_with('/'))
        .map(str::to_owned);
    let in_roots = unique(roots)
        .into_iter()
        .flat_map(|root| ["run/daemon", "run/daemons"].map(|name| join(&[&root, name])));
    unique(in_roots.chain(own))
}

/// What a contained start needs on disk (`prepareOmpDaemon`), made by the launcher before the start.
///
/// `linux`: every folder of [`folders`], so that the sandbox can mount over it; `None`. `darwin`: a new folder
/// for this session in `<home>/.omp/run/contained`, by its real path, or `None` when it cannot be made; the
/// old folders of ended sessions go. Any other platform: nothing.
pub fn prepare(env: &Env, home: &str, platform: &str) -> Option<String> {
    match platform {
        "linux" => {
            for folder in folders(env, home) {
                // A folder that cannot be made fails the start at its mount.
                let _ = private().recursive(true).create(folder);
            }
            None
        }
        "darwin" => session_folder(&join(&[home, ".omp/run/contained"])).ok(),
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
