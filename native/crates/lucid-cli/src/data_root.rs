// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where the desktop app keeps its data and where a running engine is looked for (`herdDataRoot` of
//! `harness/launcher/data_root.ts`; `wakeDiscoveryDirs` and `wakeDataRoot` of `harness/launcher/job_cli.ts`).
//! An engine publishes its discovery file in the folder of its data folder in `<home>/.lucid-engine`
//! (ADR-R014, [`token_dirs`]).
//!
//! Paths are text joined as Node's `path.join` joins them. The platform, the home folder and the two
//! folder probes are arguments; [`dirs_on_disk`] and [`engine_root_on_disk`] ask this machine.

use std::path::{Path, PathBuf};

use lucid_base::exe_path::is_fully_qualified;
use lucid_base::repo_root::join_path;
use lucid_models::engine_discovery::discovery_dir;

use crate::repo::Env;

/// The folder name of the desktop app's data.
pub const IDE_USER_DATA: &str = "lucidagentide-desktop";

/// The folder name of the Rust app's data; an instance on another port has that port at its end.
const RUST_USER_DATA: &str = "LucidAgentIDE";

/// The data folders of the installed Rust app, a release's first, then a preview's (`packaged::PORT` of lucid-app).
const RUST_INSTALLED: [&str; 2] = [RUST_USER_DATA, "LucidAgentIDE-5329"];

/// The file in such a folder that says the app is in use: it has taken over the old app's data (`old_data::DONE`).
const RUST_IN_USE: &str = "old-data-copied";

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

/// A variable that is set and not empty.
fn set<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

/// The first of the values a data folder is made of that is set and has no full path: `LUCID_DATA_ROOT`,
/// the platform's app data variable, the home folder. Such a value would be read from the working folder,
/// which is usually the project. Nothing stands in for it: the folder it names is not searched, and no
/// engine is started.
pub fn relative_value(env: &Env, platform: &str, home: &str) -> Option<&'static str> {
    let app_data = match platform {
        "win32" => Some("APPDATA"),
        "darwin" => None,
        _ => Some("XDG_CONFIG_HOME"),
    };
    std::iter::once("LUCID_DATA_ROOT")
        .chain(app_data)
        .find(|name| set(env, name).is_some_and(|v| !is_fully_qualified(v, platform)))
        .or_else(|| (!is_fully_qualified(home, platform)).then_some("the home folder"))
}

/// `rest` under the home folder, when that has a full path.
fn under_home(platform: &str, home: &str, rest: &[&str]) -> Option<String> {
    is_fully_qualified(home, platform).then(|| join_path(&[&[home], rest].concat()))
}

/// The per-user folder the desktop app's data folder lies in. `None` when it has no full path.
fn app_data_base(env: &Env, platform: &str, home: &str) -> Option<String> {
    let or = |name: &str, rest: &[&str]| match set(env, name) {
        Some(given) => is_fully_qualified(given, platform).then(|| given.to_owned()),
        None => under_home(platform, home, rest),
    };
    match platform {
        "win32" => or("APPDATA", &["AppData", "Roaming"]),
        "darwin" => under_home(platform, home, &["Library", "Application Support"]),
        _ => or("XDG_CONFIG_HOME", &[".config"]),
    }
}

/// The data root: `LUCID_DATA_ROOT` when the desktop app started this process, else the data folder of the
/// installed Rust app once that app is in use, else the Electron app's when it exists, else `<home>/.omp`, where an engine run from a checkout keeps its files.
/// `None` when the value that decides it has no full path.
pub fn data_root(
    env: &Env,
    platform: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    if let Some(given) = set(env, "LUCID_DATA_ROOT") {
        return is_fully_qualified(given, platform).then(|| given.to_owned());
    }
    let base = app_data_base(env, platform, home)?;
    let in_use = |folder: &&str| exists(&join_path(&[&base, folder, RUST_IN_USE]));
    if let Some(rust) = RUST_INSTALLED.into_iter().find(|f| in_use(f)) {
        return Some(join_path(&[&base, rust]));
    }
    let ide = join_path(&[&base, IDE_USER_DATA]);
    if exists(&ide) {
        Some(ide)
    } else {
        under_home(platform, home, &[".omp"])
    }
}

/// `<name>-<digits>`: the data folder of an app instance on another port.
fn instance_of(candidate: &str, name: &str) -> bool {
    candidate
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `root` is the data folder of the old (Electron) app, or of an instance of it on another port.
pub(crate) fn is_old_app_folder(root: &str) -> bool {
    let root = root.replace('\\', "/");
    // Lowercase: macOS and Windows take any spelling for the same folder.
    let name = root
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    name == IDE_USER_DATA || instance_of(&name, IDE_USER_DATA)
}

/// Every data folder whose engines are looked for, in order and each once: [`data_root`], then the data
/// folder of every desktop app instance that exists (the Electron app, its `-<port>` instances, the Rust app
/// and the Creator build with theirs), then `<home>/.omp`. `list` gives the names in the per-user folder. A folder
/// without a full path is left out, and no other folder takes its place.
pub fn discovery_dirs(
    env: &Env,
    platform: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
    list: &dyn Fn(&str) -> Vec<String>,
) -> Vec<String> {
    let mut dirs: Vec<String> = data_root(env, platform, home, exists).into_iter().collect();
    if let Some(base) = app_data_base(env, platform, home) {
        let names = list(&base);
        for name in [IDE_USER_DATA, RUST_USER_DATA, CREATOR_USER_DATA] {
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
    }
    dirs.extend(under_home(platform, home, &[".omp"]));
    let mut once = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if !once.contains(&dir) {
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

/// The data root an engine this program starts is given: the desktop app's ([`data_root`]), so it is the
/// app's engine to every client. `None` when that is `<home>/.omp`: a wake then starts no engine, and a
/// session's engine keeps its own default. `None` too when any of the values has no full path
/// ([`relative_value`]).
pub fn engine_data_root(
    env: &Env,
    platform: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    if relative_value(env, platform, home).is_some() {
        return None;
    }
    let root = data_root(env, platform, home, exists)?;
    (!same_dir(&root, &join_path(&[home, ".omp"]), platform)).then_some(root)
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

/// Whether a file of this name may hold an engine's token: `engine-discovery-<port>.json`, or the
/// `.json.tmp-<pid>` copy a write that was cut off leaves.
fn holds_token(name: &str) -> bool {
    name.strip_prefix("engine-discovery-")
        .and_then(|rest| rest.rsplit_once(".json"))
        .is_some_and(|(_, after)| after.is_empty() || after.starts_with(".tmp-"))
}

/// The token folder of each folder of [`dirs_on_disk`], where its engines publish their discovery files
/// (ADR-R014): in the same order, each once. None when the home folder has no full path.
pub fn token_dirs(env: &Env, home: &str) -> Vec<String> {
    if !is_fully_qualified(home, host_platform()) {
        return Vec::new();
    }
    let mut once = Vec::new();
    for data in dirs_on_disk(env, home) {
        let dir = discovery_dir(Some(&data), Path::new(home))
            .to_string_lossy()
            .into_owned();
        if !once.contains(&dir) {
            once.push(dir);
        }
    }
    once
}

/// The files of engines from before ADR-R014, which published in the data folders: the absolute path of
/// every regular file `engine-discovery-*.json` in every folder of [`dirs_on_disk`], and of the temporary
/// copies beside them. A sandbox hides them from its child. The folders of an empty environment are listed
/// too, where an app that was started without these variables keeps its files.
pub fn discovery_files(env: &Env, home: &str) -> Vec<PathBuf> {
    let mut dirs = dirs_on_disk(env, home);
    for dir in dirs_on_disk(&Env::new(), home) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let mut files = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let first = files.len();
        files.extend(
            entries
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_str().is_some_and(holds_token))
                // The type of the entry itself: a link is not followed.
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .map(|e| e.path()),
        );
        files[first..].sort_unstable();
    }
    files
}

/// [`data_root`] on this machine.
pub fn root_on_disk(env: &Env, home: &str) -> Option<String> {
    data_root(env, host_platform(), home, &on_disk)
}

/// [`engine_data_root`] on this machine.
pub fn engine_root_on_disk(env: &Env, home: &str) -> Option<String> {
    engine_data_root(env, host_platform(), home, &on_disk)
}

// The joined paths of these tests are those of Linux and macOS.
#[cfg(test)]
#[cfg(unix)]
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
    fn the_old_apps_folder_and_its_instances_are_told_from_others() {
        for (root, old) in [
            ("/c/lucidagentide-desktop", true),
            ("C:\\R\\LucidAgentIDE-Desktop-5400\\", true),
            ("/c/LucidAgentIDE-5329", false),
            ("/c/lucidagentide-desktop-old", false),
            ("/home/u/.omp", false),
        ] {
            assert_eq!(is_old_app_folder(root), old, "{root}");
        }
    }

    #[test]
    fn the_given_data_root_wins() {
        let given = env(&[("LUCID_DATA_ROOT", "/given")]);
        assert_eq!(
            data_root(&given, "darwin", HOME, &|_| true).as_deref(),
            Some("/given")
        );
    }

    #[test]
    fn else_the_installed_apps_data_folder_on_each_system_when_it_exists() {
        let mac = "/home/u/Library/Application Support/lucidagentide-desktop";
        let root = |e: &Env, platform: &str, want: &str| {
            let got = data_root(e, platform, HOME, &|p| p == want);
            assert_eq!(got.as_deref(), Some(want), "{platform}");
        };
        root(&env(&[]), "darwin", mac);
        let win = "C:/Users/u/AppData/Roaming/lucidagentide-desktop";
        let appdata = env(&[("APPDATA", "C:/Users/u/AppData/Roaming")]);
        root(&appdata, "win32", win);
        root(&env(&[]), "linux", "/home/u/.config/lucidagentide-desktop");
    }

    #[test]
    fn the_rust_app_comes_first_once_it_is_in_use() {
        let base = "/home/u/.config";
        let (old, new) = (
            format!("{base}/lucidagentide-desktop"),
            format!("{base}/LucidAgentIDE-5329"),
        );
        let in_use = format!("{new}/old-data-copied");
        let look = |present: &[&str]| {
            let exists = |p: &str| present.contains(&p);
            let names = |_: &str| vec!["LucidAgentIDE-5329".to_owned()];
            (
                data_root(&env(&[]), "linux", HOME, &exists).expect("a root"),
                discovery_dirs(&env(&[]), "linux", HOME, &exists, &names),
            )
        };
        let omp = "/home/u/.omp";
        let (root, dirs) = look(&[&old, &new, &in_use]);
        assert_eq!(root, new);
        assert_eq!(dirs, [&*new, &*old, omp]);
        // A release's folder counts before a preview's.
        let release = format!("{base}/LucidAgentIDE");
        let taken = format!("{release}/old-data-copied");
        assert_eq!(look(&[&old, &new, &in_use, &release, &taken]).0, release);
        // Opened, but its data is not taken over yet: the old app's folder counts, and an engine is still found.
        let (root, dirs) = look(&[&old, &new]);
        assert_eq!(root, old);
        assert_eq!(dirs, [&*old, &*new, omp]);
    }

    #[test]
    fn else_the_omp_folder_where_an_engine_from_a_checkout_keeps_its_files() {
        let omp = Some("/home/u/.omp");
        assert_eq!(
            data_root(&env(&[]), "darwin", HOME, &|_| false).as_deref(),
            omp
        );
        // An empty value is no value.
        let empty = env(&[("LUCID_DATA_ROOT", ""), ("XDG_CONFIG_HOME", "")]);
        assert_eq!(data_root(&empty, "linux", HOME, &|_| false).as_deref(), omp);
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
    fn a_value_without_a_full_path_roots_no_engine_and_nothing_stands_in_for_its_folder() {
        let app = "/home/u/.config/lucidagentide-desktop";
        let all = |_: &str| true;
        // Without a home folder `.omp` would be the project's own folder.
        for home in ["", ".", "home/u"] {
            let dirs = discovery_dirs(&env(&[]), "linux", home, &all, &none);
            assert!(dirs.is_empty(), "{home:?}: {dirs:?}");
            assert_eq!(engine_data_root(&env(&[]), "linux", home, &all), None);
        }
        let config = env(&[("XDG_CONFIG_HOME", "config")]);
        assert_eq!(data_root(&config, "linux", HOME, &all), None);
        assert_eq!(
            discovery_dirs(&config, "linux", HOME, &all, &none),
            ["/home/u/.omp"]
        );
        let data = env(&[("LUCID_DATA_ROOT", "data")]);
        assert_eq!(data_root(&data, "linux", HOME, &all), None);
        // The app's folders are searched for themselves, not in the given root's place.
        assert_eq!(
            discovery_dirs(&data, "linux", HOME, &|p| p == app, &none),
            [app, "/home/u/.omp"]
        );
        for (vars, name) in [(&config, "XDG_CONFIG_HOME"), (&data, "LUCID_DATA_ROOT")] {
            assert_eq!(relative_value(vars, "linux", HOME), Some(name));
            assert_eq!(engine_data_root(vars, "linux", HOME, &all), None);
        }
        // On Windows a path without a drive is not a full one.
        let drive = env(&[("APPDATA", "C:tools")]);
        assert_eq!(
            relative_value(&drive, "win32", "C:/Users/u"),
            Some("APPDATA")
        );
        assert_eq!(
            discovery_dirs(&drive, "win32", "C:/Users/u", &all, &none),
            ["C:/Users/u/.omp"]
        );
        // A variable the platform does not read does not count.
        assert_eq!(relative_value(&drive, "linux", HOME), None);
        assert_eq!(relative_value(&config, "darwin", HOME), None);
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
        assert_eq!(root_on_disk(&given, &home).as_deref(), Some("/d"));
        let app = config
            .join(IDE_USER_DATA)
            .join("engine-discovery-5319.json");
        let omp = dir.join(".omp/engine-discovery-1.json");
        std::fs::create_dir_all(dir.join(".omp")).expect("folder");
        // What a cut-off write of the TypeScript and of this program leaves.
        let cut = dir.join(".omp/engine-discovery-1.json.tmp-42");
        let cut_too = dir.join(".omp/engine-discovery-2.json.tmp-42-0");
        let others = [
            "engine-nonce-1.json",
            "engine-discovery-1.json.bak",
            "other.json",
        ];
        for file in [&app, &omp, &cut, &cut_too] {
            std::fs::write(file, "not judged").expect("file");
        }
        for name in others {
            std::fs::write(dir.join(".omp").join(name), "not a token file").expect("file");
        }
        // Names of token files that are no files: a link to one, a link to another file, a folder.
        std::os::unix::fs::symlink(&omp, dir.join(".omp/engine-discovery-3.json")).expect("link");
        std::os::unix::fs::symlink("/etc/hosts", dir.join(".omp/engine-discovery-4.json"))
            .expect("link");
        std::fs::create_dir(dir.join(".omp/engine-discovery-5.json")).expect("folder");
        if host_platform() == "linux" {
            assert_eq!(
                discovery_files(&env(&[]), &home),
                [app.clone(), omp.clone(), cut.clone(), cut_too.clone()]
            );
            // A value without a full path does not take the default folders out of the list.
            let relative = env(&[("XDG_CONFIG_HOME", "cfg"), ("LUCID_DATA_ROOT", "data")]);
            assert_eq!(discovery_files(&relative, &home), [omp, cut, cut_too, app]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
