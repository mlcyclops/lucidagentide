// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where the desktop app keeps its data and where a running engine is looked for (`herdDataRoot` of
//! `harness/launcher/herd_cli.ts`; `wakeDiscoveryDirs` and `wakeDataRoot` of `harness/launcher/job_cli.ts`).
//!
//! Paths are text joined as Node's `path.join` joins them. The platform, the home folder and the two
//! folder probes are arguments; [`dirs_on_disk`] and [`engine_root_on_disk`] ask this machine.

use std::path::{Path, PathBuf};

use lucid_base::exe_path::is_fully_qualified;
use lucid_base::repo_root::join_path;

use crate::repo::Env;

/// The folder name of the desktop app's data.
pub const IDE_USER_DATA: &str = "lucidagentide-desktop";

/// The folder name of the Creator build's data.
const CREATOR_USER_DATA: &str = "LucidCreator";

/// Node's `process.platform` of this build.
pub(crate) fn host_platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// A variable that holds a folder with a full path. One that is empty or relative counts as not set: a
/// relative folder would be looked for in the working folder, which is usually the project.
fn set<'a>(env: &'a Env, name: &str, platform: &str) -> Option<&'a str> {
    env.get(name)
        .map(String::as_str)
        .filter(|v| is_fully_qualified(v, platform))
}

/// The per-user folder the desktop app's data folder lies in.
fn app_data_base(env: &Env, platform: &str, home: &str) -> String {
    let or = |name: &str, rest: &[&str]| {
        set(env, name, platform)
            .map_or_else(|| join_path(&[&[home], rest].concat()), ToOwned::to_owned)
    };
    match platform {
        "win32" => or("APPDATA", &["AppData", "Roaming"]),
        "darwin" => join_path(&[home, "Library", "Application Support"]),
        _ => or("XDG_CONFIG_HOME", &[".config"]),
    }
}

/// The data root: `LUCID_DATA_ROOT` when the desktop app started this process, else the installed app's
/// data folder when it exists, else `<home>/.omp`, where an engine run from a checkout keeps its files.
pub fn data_root(env: &Env, platform: &str, home: &str, exists: &dyn Fn(&str) -> bool) -> String {
    if let Some(given) = set(env, "LUCID_DATA_ROOT", platform) {
        return given.to_owned();
    }
    let ide = join_path(&[&app_data_base(env, platform, home), IDE_USER_DATA]);
    if exists(&ide) {
        ide
    } else {
        join_path(&[home, ".omp"])
    }
}

/// `<name>-<digits>`: the data folder of an app instance on another port.
fn instance_of(candidate: &str, name: &str) -> bool {
    candidate
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// Every folder a running engine is looked for in, in order and each once: [`data_root`], then the data
/// folder of every desktop app instance that exists (the app, its `-<port>` instances, the Creator build
/// and its instances), then `<home>/.omp`. `list` gives the names in the per-user folder. A folder
/// without a full path (the home folder is not known, or is relative) is left out.
pub fn discovery_dirs(
    env: &Env,
    platform: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
    list: &dyn Fn(&str) -> Vec<String>,
) -> Vec<String> {
    let base = app_data_base(env, platform, home);
    let names = list(&base);
    let mut dirs = vec![data_root(env, platform, home, exists)];
    for name in [IDE_USER_DATA, CREATOR_USER_DATA] {
        let mut ports: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|n| instance_of(n, name))
            .collect();
        ports.sort_unstable();
        dirs.extend(
            std::iter::once(name)
                .chain(ports)
                .map(|n| join_path(&[&base, n]))
                .filter(|d| exists(d)),
        );
    }
    dirs.push(join_path(&[home, ".omp"]));
    let mut once = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if is_fully_qualified(&dir, platform) && !once.contains(&dir) {
            once.push(dir);
        }
    }
    once
}

/// Whether two spellings name one folder: the separators and a trailing one do not count, and neither
/// does the case on Windows and macOS.
fn same_dir(a: &str, b: &str, platform: &str) -> bool {
    let normal = |p: &str| {
        let slashes = p.replace('\\', "/");
        let trimmed = slashes.trim_end_matches('/');
        if matches!(platform, "win32" | "darwin") {
            trimmed.to_lowercase()
        } else {
            trimmed.to_owned()
        }
    };
    normal(a) == normal(b)
}

/// The data root of an engine this program starts: the desktop app's ([`data_root`]), so the engine
/// publishes its discovery file where the app's own engine does. `None` when that is `<home>/.omp`:
/// an agent in a sandbox may write there, so no token file is published there. `None` too when the
/// folder has no full path.
pub fn engine_data_root(
    env: &Env,
    platform: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let root = data_root(env, platform, home, exists);
    let own = is_fully_qualified(&root, platform)
        && !same_dir(&root, &join_path(&[home, ".omp"]), platform);
    own.then_some(root)
}

fn on_disk(path: &str) -> bool {
    Path::new(path).exists()
}

/// The names in a folder; none when it cannot be read.
fn names_in(dir: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// [`discovery_dirs`] on this machine.
pub fn dirs_on_disk(env: &Env, home: &str) -> Vec<String> {
    discovery_dirs(env, host_platform(), home, &on_disk, &names_in)
}

/// The absolute path of every `engine-discovery-*.json` in every folder of [`dirs_on_disk`]. Each may
/// hold an engine's token, so a sandbox hides them all from its child. Nothing about a file is judged:
/// its owner, its mode and its text do not count. A folder that cannot be read adds none, and a file
/// that appears later is not in the list.
pub fn discovery_files(env: &Env, home: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in dirs_on_disk(env, home) {
        files.extend(
            names_in(&dir)
                .into_iter()
                .filter(|n| {
                    let json = Path::new(n).extension();
                    n.starts_with("engine-discovery-")
                        && json.is_some_and(|e| e.eq_ignore_ascii_case("json"))
                })
                .map(|n| Path::new(&dir).join(n)),
        );
    }
    files
}

/// [`data_root`] on this machine.
pub fn root_on_disk(env: &Env, home: &str) -> String {
    data_root(env, host_platform(), home, &on_disk)
}

/// [`engine_data_root`] on this machine.
pub fn engine_root_on_disk(env: &Env, home: &str) -> Option<String> {
    engine_data_root(env, host_platform(), home, &on_disk)
}

// The joined paths of these tests are those of Linux and macOS.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const HOME: &str = "/home/u";

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn none(_: &str) -> Vec<String> {
        Vec::new()
    }

    // harness/launcher/herd_cli.test.ts: "the IDE's data root from a plain terminal".
    #[test]
    fn the_given_data_root_wins() {
        let given = env(&[("LUCID_DATA_ROOT", "/given")]);
        assert_eq!(data_root(&given, "darwin", HOME, &|_| true), "/given");
    }

    #[test]
    fn else_the_installed_apps_data_folder_on_each_system_when_it_exists() {
        let mac = "/home/u/Library/Application Support/lucidagentide-desktop";
        assert_eq!(data_root(&env(&[]), "darwin", HOME, &|p| p == mac), mac);
        let win = "C:/Users/u/AppData/Roaming/lucidagentide-desktop";
        let appdata = env(&[("APPDATA", "C:/Users/u/AppData/Roaming")]);
        assert_eq!(data_root(&appdata, "win32", HOME, &|p| p == win), win);
        let linux = "/home/u/.config/lucidagentide-desktop";
        assert_eq!(data_root(&env(&[]), "linux", HOME, &|p| p == linux), linux);
    }

    #[test]
    fn else_the_omp_folder_where_an_engine_from_a_checkout_keeps_its_files() {
        assert_eq!(
            data_root(&env(&[]), "darwin", HOME, &|_| false),
            "/home/u/.omp"
        );
        // An empty value is no value.
        let empty = env(&[("LUCID_DATA_ROOT", ""), ("XDG_CONFIG_HOME", "")]);
        assert_eq!(data_root(&empty, "linux", HOME, &|_| false), "/home/u/.omp");
    }

    // harness/launcher/job_cli.test.ts: "discovery roots".
    #[test]
    fn without_a_given_root_the_apps_data_folder_is_searched_before_the_omp_folder() {
        let mac = "/home/u/Library/Application Support/lucidagentide-desktop";
        assert_eq!(
            discovery_dirs(&env(&[]), "darwin", HOME, &|p| p == mac, &none),
            [mac, "/home/u/.omp"]
        );
        let win = "C:/Users/u/AppData/Roaming/lucidagentide-desktop";
        let appdata = env(&[("APPDATA", "C:/Users/u/AppData/Roaming")]);
        assert_eq!(
            discovery_dirs(&appdata, "win32", "C:/Users/u", &|p| p == win, &none),
            [win, "C:/Users/u/.omp"]
        );
    }

    #[test]
    fn a_given_root_comes_first_and_no_installed_app_leaves_the_omp_folder_alone() {
        let given = env(&[("LUCID_DATA_ROOT", "/d")]);
        assert_eq!(
            discovery_dirs(&given, "linux", HOME, &|_| false, &none),
            ["/d", "/home/u/.omp"]
        );
        assert_eq!(
            discovery_dirs(&env(&[]), "linux", HOME, &|_| false, &none),
            ["/home/u/.omp"]
        );
    }

    #[test]
    fn an_instance_on_another_port_and_the_creator_build_are_found_too() {
        let present = [
            "/home/u/.config/lucidagentide-desktop",
            "/home/u/.config/lucidagentide-desktop-5400",
            "/home/u/.config/LucidCreator",
            "/home/u/.config/LucidCreator-5401",
        ];
        let names = |_: &str| {
            [
                "lucidagentide-desktop",
                "lucidagentide-desktop-5400",
                "lucidagentide-desktop-old",
                "LucidCreator",
                "LucidCreator-5401",
                "other",
            ]
            .map(str::to_owned)
            .to_vec()
        };
        let dirs = discovery_dirs(&env(&[]), "linux", HOME, &|p| present.contains(&p), &names);
        assert_eq!(dirs[..4], present);
        assert_eq!(dirs[4..], ["/home/u/.omp"]);
    }

    // harness/launcher/job_cli_accept.test.ts: "where a wake looks for a running engine".
    #[test]
    fn the_acceptance_cases_of_the_search() {
        let ud = "/Users/u/Library/Application Support/lucidagentide-desktop";
        let dirs = discovery_dirs(&env(&[]), "darwin", "/Users/u", &|p| p == ud, &none);
        assert!(dirs.iter().any(|d| d == ud), "{dirs:?}");
        assert!(dirs.iter().any(|d| d == "/Users/u/.omp"), "{dirs:?}");
        let given = env(&[("LUCID_DATA_ROOT", "/data")]);
        assert_eq!(
            discovery_dirs(&given, "linux", HOME, &|_| true, &none)[0],
            "/data"
        );
    }

    // harness/launcher/job_cli.test.ts: "the data root is the app's userData, never ~/.omp".
    #[test]
    fn the_root_of_a_started_engine_is_the_apps_and_never_the_omp_folder() {
        let app = "/home/u/.config/lucidagentide-desktop";
        let root = |e: &Env, platform: &str, home: &str, exists: &dyn Fn(&str) -> bool| {
            engine_data_root(e, platform, home, exists)
        };
        assert_eq!(
            root(&env(&[]), "linux", HOME, &|p| p == app).as_deref(),
            Some(app)
        );
        assert_eq!(root(&env(&[]), "linux", HOME, &|_| false), None);
        let omp = env(&[("LUCID_DATA_ROOT", "/home/u/.omp")]);
        assert_eq!(root(&omp, "linux", HOME, &|_| true), None);
        // Another spelling of the same folder on Windows.
        let spelled = env(&[("LUCID_DATA_ROOT", "C:\\Users\\U\\.OMP\\")]);
        assert_eq!(root(&spelled, "win32", "C:\\Users\\u", &|_| true), None);
    }

    #[test]
    fn a_folder_without_a_full_path_is_never_searched_or_rooted() {
        // Without a home folder `.omp` would be the project's own folder.
        for home in ["", ".", "home/u"] {
            let dirs = discovery_dirs(&env(&[]), "linux", home, &|_| true, &none);
            assert!(dirs.is_empty(), "{home:?}: {dirs:?}");
            assert_eq!(
                engine_data_root(&env(&[]), "linux", home, &|_| true),
                None,
                "{home:?}"
            );
        }
        // A relative data root counts as not set.
        let relative = env(&[("LUCID_DATA_ROOT", "data"), ("XDG_CONFIG_HOME", "config")]);
        assert_eq!(
            data_root(&relative, "linux", HOME, &|_| false),
            "/home/u/.omp"
        );
        assert_eq!(
            discovery_dirs(&relative, "linux", HOME, &|_| false, &none),
            ["/home/u/.omp"]
        );
        assert_eq!(engine_data_root(&relative, "linux", HOME, &|_| false), None);
        // On Windows a path without a drive is not a full one.
        let drive = env(&[("LUCID_DATA_ROOT", "\\data"), ("APPDATA", "C:tools")]);
        assert_eq!(
            discovery_dirs(&drive, "win32", "C:/Users/u", &|_| false, &none),
            ["C:/Users/u/.omp"]
        );
    }

    #[test]
    fn the_folders_of_this_machine_are_read_from_disk() {
        let dir = std::env::temp_dir().join(format!("lucid-cli-roots-{}", std::process::id()));
        let config = dir.join(".config");
        for name in [IDE_USER_DATA, "lucidagentide-desktop-5400", "unrelated"] {
            std::fs::create_dir_all(config.join(name)).expect("folder");
        }
        let home = dir.to_string_lossy().into_owned();
        let join = |rest: &str| format!("{home}/{rest}");
        if host_platform() == "linux" {
            assert_eq!(
                dirs_on_disk(&env(&[]), &home),
                [
                    join(".config/lucidagentide-desktop"),
                    join(".config/lucidagentide-desktop-5400"),
                    join(".omp")
                ]
            );
            assert_eq!(
                engine_root_on_disk(&env(&[]), &home),
                Some(join(".config/lucidagentide-desktop"))
            );
        }
        let given = env(&[("LUCID_DATA_ROOT", "/d")]);
        assert_eq!(root_on_disk(&given, &home), "/d");
        let app = config
            .join(IDE_USER_DATA)
            .join("engine-discovery-5319.json");
        let omp = dir.join(".omp/engine-discovery-1.json");
        std::fs::create_dir_all(dir.join(".omp")).expect("folder");
        for file in [&app, &omp, &dir.join(".omp/engine-nonce-1.json")] {
            std::fs::write(file, "not judged").expect("file");
        }
        if host_platform() == "linux" {
            assert_eq!(discovery_files(&env(&[]), &home), [app, omp]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
