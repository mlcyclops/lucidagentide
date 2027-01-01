// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An installed app: where its engine, Bun, omp and Python are, and that all of them are there. `cargo
//! xtask package` writes `resources/parts.json` with what a start needs; without that file this is a
//! source checkout. Nothing outside the package stands in for a part of it.
//!
//! Every start looks whether each file is there with its size. What is in the files is compared once for an installed
//! version ([`Package::check_once`]), and again when the engine did not start.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use lucid_shell::engine::launch::runtime_path;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

/// The port that names the data folder of a preview (`LucidAgentIDE-5329`), next to the released app's 5319: the two
/// are then two instances, as with `LUCID_PORT`, and share what instances share (`~/.omp`: sessions, settings,
/// models). A release has the released app's port, so its folder is `LucidAgentIDE`.
/// `lucid` in a terminal looks for these folders by their names: `RUST_INSTALLED` in `lucid-cli/src/data_root.rs`, and
/// its twin `harness/launcher/data_root.ts`.
pub(crate) const PORT: &str = "5329";

/// Which app a package is, as `cargo xtask package` wrote it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Channel {
    /// Runs beside the released app and registers nothing.
    #[default]
    Preview,
    /// Takes the released app's place: its port and names, the `lucid://` scheme, its system tasks and its browser
    /// relay host.
    Release,
}

/// A file that a start needs, as `parts.json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Part {
    /// What it is, for the user.
    what: String,
    size: u64,
    sha256: String,
}

/// The list `cargo xtask package` writes.
#[derive(Debug, Deserialize)]
struct List {
    #[serde(default)]
    channel: Channel,
    /// By the path from `resources`.
    needs: BTreeMap<String, Part>,
}

/// The folders of an installed app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Package {
    /// A preview or a release.
    pub(crate) channel: Channel,
    /// `process.resourcesPath`.
    pub(crate) resources: PathBuf,
    /// The Bun of the package.
    pub(crate) bun: PathBuf,
    omp: PathBuf,
    python: PathBuf,
    needs: Vec<(PathBuf, Part)>,
    /// Names this list in this place.
    stamp: String,
}

/// Where the files of the program `exe` are when it is installed, whether they are whole or not.
pub(crate) fn resources_of(exe: &Path, platform: &str) -> Option<PathBuf> {
    // The menu entry or a link may lead here through a symlink.
    let exe = exe
        .canonicalize()
        .map_or_else(|_| exe.to_owned(), |p| plain(&p));
    let dir = exe.parent()?;
    Some(if platform == "darwin" {
        dir.with_file_name("Resources")
    } else {
        dir.join("resources")
    })
}

/// The package the program `exe` belongs to, or `None` in a source checkout.
///
/// # Errors
/// The user-facing reason when a part is missing, naming it.
pub(crate) fn find(exe: &Path, platform: &str) -> Result<Option<Package>, String> {
    let Some(resources) = resources_of(exe, platform) else {
        return Ok(None);
    };
    let record = resources.join("parts.json");
    let text = match std::fs::read_to_string(&record) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !resources.join("repo").is_dir() => {
            return Ok(None);
        }
        Err(e) => return Err(incomplete("its list of parts", &record, &e.to_string())),
    };
    let bad = |why: &str| incomplete("its list of parts", &record, why);
    let list: List = serde_json::from_str(&text).map_err(|e| bad(&e.to_string()))?;
    if list.needs.is_empty() {
        return Err(bad("it names none"));
    }
    let mut needs = Vec::with_capacity(list.needs.len());
    for (path, part) in list.needs {
        if !Path::new(&path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(bad(&format!("{path} is not in the package")));
        }
        let at = join(&resources, &path);
        let wrong = match std::fs::metadata(&at) {
            Err(e) => Some(e.to_string()),
            Ok(m) if !m.is_file() => Some("it is no file".to_owned()),
            Ok(m) if m.len() != part.size => {
                Some(format!("it has {} of {} bytes", m.len(), part.size))
            }
            Ok(_) => None,
        };
        if let Some(why) = wrong {
            return Err(incomplete(&part.what, &at, &why));
        }
        needs.push((at, part));
    }
    let win = platform == "win32";
    let ext = if win { ".exe" } else { "" };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    let python = if win { "python.exe" } else { "bin/python3" };
    Ok(Some(Package {
        channel: list.channel,
        bun: join(&resources, &format!("runtimes/bun{ext}")),
        omp: join(&resources, &format!("repo/node_modules/.bin/omp{ext}")),
        python: join(
            &resources,
            &format!("runtimes/python-{platform}-{arch}/{python}"),
        ),
        needs,
        stamp: hex(Sha256::new()
            .chain_update(&text)
            .chain_update(resources.as_os_str().as_encoded_bytes())),
        resources,
    }))
}

/// What keeps an installed app to its own data folder `data` and `~/.omp`:
/// - `LUCID_JOB_TASK_OWNER`, in a preview, which runs beside an installed LUCID: it is one of several installs on the
///   job list, so it registers no system task and no browser relay host and changes none of another install
///   (`desktop/job_os_task.ts`, `desktop/browser_relay_host.ts`). A release is the install those belong to;
/// - Bun keeps the files it has translated in the data folder, not in `~/.bun`.
pub(crate) fn own_env(data: &Path, channel: Channel) -> Vec<(String, String)> {
    let mut env = vec![(
        "BUN_RUNTIME_TRANSPILER_CACHE_PATH".to_owned(),
        data.join("bun-cache").display().to_string(),
    )];
    if channel == Channel::Preview {
        env.push((
            "LUCID_JOB_TASK_OWNER".to_owned(),
            format!("rust:{}", data.display()),
        ));
    }
    env
}

/// What the installed LUCID and this app both use in `~/.omp`: settings, the vault's file, the job list.
const SHARED: [&str; 3] = [
    "lucid-gui.json",
    "lucid-engine-vault/secrets.v1.json",
    "lucid-scheduled-jobs.json",
];

/// The day of `now` in UTC, as `YYYY-MM-DD`.
pub(crate) fn day(now: std::time::SystemTime) -> String {
    let secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // Howard Hinnant's days-to-civil, for days since 1970-01-01.
    let z = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Before this app's first start: copies of [`SHARED`] from `omp` (`~/.omp`) into `omp/lucid-preview-backup-<day>`,
/// once. `data` is this app's own folder and remembers that it is done; a backup folder that is there is never
/// written over. A file that is not there is skipped. Returns the folder when it made one.
///
/// # Errors
/// One sentence, when a copy cannot be made: the app then does not start, and nothing half is left.
pub(crate) fn backup_once(omp: &Path, data: &Path, day: &str) -> Result<Option<PathBuf>, String> {
    let done = data.join("preview-backup-done");
    if done.exists() {
        return Ok(None);
    }
    let to = omp.join(format!("lucid-preview-backup-{day}"));
    let there: Vec<&str> = SHARED
        .into_iter()
        .filter(|f| omp.join(f).is_file())
        .collect();
    let made = if to.exists() || there.is_empty() {
        None
    } else {
        // Under another name until it is whole: a folder with the real name counts as the copy, also after the app was
        // ended in the middle of it. The same name every day, so that what is left of it is found and removed.
        let part = omp.join("lucid-preview-backup.part");
        let copy = || -> std::io::Result<()> {
            if part.exists() {
                std::fs::remove_dir_all(&part)?;
            }
            private_dir(&part)?;
            for f in &there {
                let (from, copy) = (omp.join(f), part.join(f));
                if let Some(dir) = copy.parent() {
                    private_dir(dir)?;
                }
                let bytes = std::fs::copy(&from, &copy)?;
                let meta = std::fs::metadata(&from)?;
                if bytes != meta.len() {
                    return Err(std::io::Error::other(format!(
                        "{f} changed while it was copied"
                    )));
                }
                // `fs::copy` keeps the mode; said again, for a system where it does not.
                std::fs::set_permissions(&copy, meta.permissions())?;
            }
            std::fs::rename(&part, &to)
        };
        if let Err(e) = copy() {
            let _ = std::fs::remove_dir_all(&part);
            return Err(format!(
                "Lucid Agent (Rust) did not start: it could not copy your settings, keys and jobs to {} before its first start ({e}).",
                to.display()
            ));
        }
        Some(to)
    };
    std::fs::create_dir_all(data)
        .and_then(|()| std::fs::write(&done, day))
        .map_err(|e| {
            format!(
                "Lucid Agent (Rust) did not start: it could not write into its data folder {} ({e}).",
                data.display()
            )
        })?;
    Ok(made)
}

/// A folder only this user can open.
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

fn hex(hash: Sha256) -> String {
    format!("{:x}", hash.finalize())
}

fn incomplete(what: &str, at: &Path, why: &str) -> String {
    format!(
        "This installation of LUCID is damaged: {what} cannot be used ({}: {why}). Install LUCID again.",
        at.display()
    )
}

/// `path` with the system's own separators: Bun and omp compare paths as text.
fn join(root: &Path, path: &str) -> PathBuf {
    path.split('/').fold(root.to_owned(), |p, s| p.join(s))
}

/// Without the `\\?\` that Windows puts before a canonical path and that Bun does not take.
fn plain(path: &Path) -> PathBuf {
    path.to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .filter(|p| p.as_bytes().get(1) == Some(&b':'))
        .map_or_else(|| path.to_owned(), PathBuf::from)
}

impl Package {
    /// The engine's repository folder.
    pub(crate) fn repo(&self) -> PathBuf {
        self.resources.join("repo")
    }

    /// How Bun starts the engine, from the repository folder. No `.ts` is a problem in a protected folder any more, as
    /// it was with the Bun of ADR-0260 (docs/parity/packaging.md).
    pub(crate) fn engine_args() -> Vec<String> {
        ["run", "desktop/dev.ts"].map(str::to_owned).into()
    }

    /// Compares the content of every file a start needs.
    ///
    /// # Errors
    /// The user-facing reason, naming the first file that is not the one of the package.
    pub(crate) fn check(&self) -> Result<(), String> {
        let differs = |(at, part): &(PathBuf, Part)| {
            let mut hash = Sha256::new();
            let why =
                match std::fs::File::open(at).and_then(|mut f| std::io::copy(&mut f, &mut hash)) {
                    Err(e) => e.to_string(),
                    Ok(_) if hex(hash) == part.sha256 => return None,
                    Ok(_) => "it is not the file of this version".to_owned(),
                };
            Some(incomplete(&part.what, at, &why))
        };
        // Side by side, so that it takes as long as the largest file.
        std::thread::scope(|s| {
            let all: Vec<_> = self
                .needs
                .iter()
                .map(|need| s.spawn(move || differs(need)))
                .collect();
            // A comparison that broke off has not passed.
            let broken = |_| Some("The files of LUCID could not be compared.".to_owned());
            all.into_iter()
                .find_map(|t| t.join().unwrap_or_else(broken))
        })
        .map_or(Ok(()), Err)
    }

    /// [`Self::check`], unless it passed for this version in this place before. `data` is the folder that remembers it.
    ///
    /// # Errors
    /// As for [`Self::check`].
    pub(crate) fn check_once(&self, data: &Path) -> Result<(), String> {
        let passed = data.join("package-checked");
        if std::fs::read_to_string(&passed).is_ok_and(|s| s == self.stamp) {
            return Ok(());
        }
        self.check()?;
        // Not remembered: the next start compares again.
        let _ = std::fs::create_dir_all(data).and_then(|()| std::fs::write(&passed, &self.stamp));
        Ok(())
    }

    /// `ensureRuntimes` of an installed app: its own programs, whatever the environment says. `LUCID_OMP_ONLY`
    /// keeps the engine from trying an omp of the user's.
    pub(crate) fn env(
        &self,
        inherited_path: Option<&str>,
        platform: &str,
    ) -> Vec<(String, String)> {
        let path = runtime_path(
            Some(&self.bun),
            // No app-managed omp: the package has one.
            Path::new(""),
            inherited_path,
            &self.repo(),
            platform,
            Path::exists,
        );
        let text = |p: &Path| p.display().to_string();
        [
            ("LUCID_BUN_BIN", text(&self.bun)),
            ("LUCID_OMP_BIN", text(&self.omp)),
            ("LUCID_OMP_ONLY", text(&self.omp)),
            ("SCANNER_PYTHON", text(&self.python)),
            ("PATH", path),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .into()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::boot::platform;

    const ENGINE: &str = "the engine's text";

    /// A package in a folder with a blank and an umlaut. Returns the program.
    pub(crate) fn package(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "lucid packaged {name} \u{fc} {}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, resources) = if platform() == "darwin" {
            (root.join("Contents/MacOS"), root.join("Contents/Resources"))
        } else {
            (root.clone(), root.join("resources"))
        };
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::create_dir_all(resources.join("repo").join("desktop")).expect("resources");
        let exe = dir.join("lucid-app");
        std::fs::write(&exe, "").expect("program");
        std::fs::write(resources.join("repo/desktop/dev.ts"), ENGINE).expect("engine");
        let list = serde_json::json!({ "needs": { "repo/desktop/dev.ts": {
            "what": "the engine", "size": ENGINE.len(), "sha256": hex(Sha256::new().chain_update(ENGINE)) } } });
        std::fs::write(resources.join("parts.json"), list.to_string()).expect("list");
        exe
    }

    pub(crate) fn found(exe: &Path) -> Package {
        find(exe, platform()).expect("complete").expect("a package")
    }

    #[test]
    fn a_missing_part_is_named() {
        let exe = package("missing");
        let p = found(&exe);
        std::fs::remove_file(p.repo().join("desktop").join("dev.ts")).expect("remove");
        let why = find(&exe, platform()).expect_err("incomplete");
        assert!(
            why.contains("the engine") && why.contains("dev.ts"),
            "{why}"
        );
        for list in ["", "{}", r#"{"needs":{}}"#] {
            std::fs::write(p.resources.join("parts.json"), list).expect("list");
            let why = find(&exe, platform()).expect_err("no list");
            assert!(why.contains("list of parts"), "{why}");
        }
        std::fs::remove_file(p.resources.join("parts.json")).expect("remove");
        find(&exe, platform()).expect_err("an engine without a list is no checkout");
        std::fs::remove_dir_all(p.repo()).expect("remove");
        assert_eq!(find(&exe, platform()), Ok(None));
    }

    #[test]
    fn only_the_package_s_own_programs_are_named() {
        let p = found(&package("own"));
        std::fs::create_dir_all(p.bun.parent().expect("dir")).expect("runtimes");
        let env = p.env(Some("inherited"), platform());
        let get = |k: &str| &env.iter().find(|(n, _)| n == k).expect(k).1;
        assert_eq!(get("LUCID_OMP_ONLY"), get("LUCID_OMP_BIN"));
        for k in ["LUCID_BUN_BIN", "LUCID_OMP_ONLY", "SCANNER_PYTHON"] {
            assert!(Path::new(get(k)).starts_with(&p.resources), "{k}");
        }
        let dirs: Vec<_> = std::env::split_paths(get("PATH")).collect();
        let runtimes = p.resources.join("runtimes");
        assert_eq!(dirs, [runtimes, PathBuf::from("inherited")]);
    }

    #[test]
    fn a_cut_a_swapped_and_a_foreign_part_are_named() {
        let exe = package("cut");
        let p = found(&exe);
        let (engine, data) = (
            p.repo().join("desktop").join("dev.ts"),
            p.resources.join("data"),
        );
        std::fs::write(&engine, "").expect("cut");
        let why = find(&exe, platform()).expect_err("cut");
        assert!(
            why.contains("the engine") && why.contains("0 of 17 bytes"),
            "{why}"
        );
        // The same length, so only the content tells.
        std::fs::write(&engine, ENGINE.to_uppercase()).expect("swap");
        for why in [p.check(), p.check_once(&data)] {
            let why = why.expect_err("swapped");
            assert!(
                why.contains("the engine") && why.contains("Install LUCID again"),
                "{why}"
            );
        }
        assert!(!data.exists(), "a check that failed is not remembered");
        let list = p.resources.join("parts.json");
        let text = std::fs::read_to_string(&list).expect("list");
        std::fs::write(&list, text.replace("repo/", "../repo/")).expect("list");
        let why = find(&exe, platform()).expect_err("outside");
        assert!(why.contains("is not in the package"), "{why}");
    }

    #[test]
    fn only_a_preview_leaves_the_system_tasks_to_the_installed_app() {
        let data = Path::new("/home/u/.config/LucidAgentIDE-5329");
        for (channel, owner) in [
            (
                Channel::Preview,
                Some("rust:/home/u/.config/LucidAgentIDE-5329"),
            ),
            (Channel::Release, None),
        ] {
            let env = own_env(data, channel);
            let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
            assert_eq!(get("LUCID_JOB_TASK_OWNER"), owner, "{channel:?}");
            let cache = get("BUN_RUNTIME_TRANSPILER_CACHE_PATH").expect("cache");
            assert!(Path::new(cache).starts_with(data));
        }
    }

    /// A home with the three shared files (the vault's 0600) and an empty data folder. Returns `(omp, data)`.
    fn shared_home(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("lucid-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (omp, data) = (root.join(".omp"), root.join("data"));
        std::fs::create_dir_all(omp.join("lucid-engine-vault")).unwrap();
        for f in SHARED {
            std::fs::write(omp.join(f), format!("text of {f}")).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let vault = omp.join(SHARED[1]);
            std::fs::set_permissions(vault, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::set_permissions(omp.join(SHARED[0]), std::fs::Permissions::from_mode(0o644))
                .unwrap();
        }
        (omp, data)
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn the_first_start_copies_the_three_and_the_second_nothing() {
        let (omp, data) = shared_home("first");
        let to = backup_once(&omp, &data, "2026-12-24")
            .unwrap()
            .expect("a backup");
        assert_eq!(to, omp.join("lucid-preview-backup-2026-12-24"));
        for f in SHARED {
            assert_eq!(
                std::fs::read_to_string(to.join(f)).unwrap(),
                format!("text of {f}")
            );
        }
        #[cfg(unix)]
        {
            assert_eq!(mode(&to), 0o700);
            assert_eq!(
                mode(&to.join(SHARED[1])),
                0o600,
                "the vault's file stays private"
            );
            assert_eq!(mode(&to.join(SHARED[0])), 0o644, "as its original");
        }
        // The second start, also on another day, and after the user changed the settings: nothing is copied.
        std::fs::write(omp.join(SHARED[0]), "changed").unwrap();
        assert_eq!(backup_once(&omp, &data, "2026-12-25"), Ok(None));
        assert!(!omp.join("lucid-preview-backup-2026-12-25").exists());
        assert_eq!(
            std::fs::read_to_string(to.join(SHARED[0])).unwrap(),
            "text of lucid-gui.json"
        );
    }

    #[test]
    fn a_file_that_is_not_there_is_skipped() {
        let (omp, data) = shared_home("missing");
        std::fs::remove_file(omp.join(SHARED[2])).unwrap();
        let to = backup_once(&omp, &data, "2026-12-24")
            .unwrap()
            .expect("a backup");
        assert!(to.join(SHARED[0]).is_file() && to.join(SHARED[1]).is_file());
        assert!(!to.join(SHARED[2]).exists());
        // A new account: nothing to copy, no folder, and the start goes on.
        let (omp, data) = shared_home("none");
        std::fs::remove_dir_all(&omp).unwrap();
        assert_eq!(backup_once(&omp, &data, "2026-12-24"), Ok(None));
        assert!(!omp.exists());
    }

    #[test]
    fn a_backup_folder_that_is_there_is_not_written_over() {
        let (omp, data) = shared_home("there");
        let to = omp.join("lucid-preview-backup-2026-12-24");
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join(SHARED[0]), "the older copy").unwrap();
        assert_eq!(backup_once(&omp, &data, "2026-12-24"), Ok(None));
        assert_eq!(
            std::fs::read_to_string(to.join(SHARED[0])).unwrap(),
            "the older copy"
        );
        assert!(!to.join(SHARED[2]).exists());
    }

    /// The app was ended while it copied: the next start copies all three, on the same day and on another one.
    #[test]
    fn a_copy_that_was_cut_off_is_made_again() {
        for day in ["2026-12-24", "2026-12-25"] {
            let (omp, data) = shared_home(&format!("cut-{day}"));
            // A first start that cannot remember it is done; then what it copied is cut down to one file.
            std::fs::create_dir_all(data.parent().unwrap()).unwrap();
            std::fs::write(&data, "no folder").unwrap();
            backup_once(&omp, &data, "2026-12-24").unwrap_err();
            std::fs::remove_file(&data).unwrap();
            let left = omp.join("lucid-preview-backup.part");
            std::fs::rename(omp.join("lucid-preview-backup-2026-12-24"), &left).unwrap();
            std::fs::remove_file(left.join(SHARED[1])).unwrap();
            std::fs::write(left.join(SHARED[0]), "half").unwrap();

            let to = backup_once(&omp, &data, day).unwrap().expect("a backup");
            for f in SHARED {
                assert_eq!(
                    std::fs::read_to_string(to.join(f)).unwrap(),
                    format!("text of {f}")
                );
            }
            assert!(!left.exists(), "nothing half is left");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_fails_stops_the_start_and_is_tried_again() {
        use std::os::unix::fs::PermissionsExt as _;
        let (omp, data) = shared_home("fails");
        // Root reads everything: the test means a user.
        let vault = omp.join(SHARED[1]);
        std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&vault).is_ok() {
            return;
        }
        let e = backup_once(&omp, &data, "2026-12-24").unwrap_err();
        assert!(
            e.starts_with("Lucid Agent (Rust) did not start: it could not copy"),
            "{e}"
        );
        assert!(!e.contains('\n'), "one sentence: {e}");
        assert!(
            !omp.join("lucid-preview-backup-2026-12-24").exists(),
            "nothing half is left"
        );
        assert!(
            !data.join("preview-backup-done").exists(),
            "not remembered as done"
        );
        std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(backup_once(&omp, &data, "2026-12-24").unwrap().is_some());
    }

    #[test]
    fn a_day_is_written_as_year_month_day() {
        let at = |s: u64| day(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
        assert_eq!(at(0), "1970-01-01");
        assert_eq!(at(951_782_400), "2000-02-29");
        assert_eq!(at(1_798_070_400), "2026-12-24");
        assert_eq!(at(1_798_070_400 + 86_399), "2026-12-24");
    }

    #[test]
    fn a_version_is_compared_once() {
        let exe = package("once");
        let p = found(&exe);
        let data = p.resources.join("data");
        p.check_once(&data).expect("whole");
        let engine = p.repo().join("desktop").join("dev.ts");
        std::fs::write(&engine, ENGINE.to_uppercase()).expect("swap");
        p.check_once(&data).expect("remembered");
        p.check().expect_err("asked again after a failed start");
        // Another version in the same place.
        let list = p.resources.join("parts.json");
        let text = std::fs::read_to_string(&list).expect("list");
        std::fs::write(&list, format!("{text} ")).expect("list");
        found(&exe)
            .check_once(&data)
            .expect_err("a new version is compared");
    }

    #[test]
    fn a_drive_path_loses_only_the_prefix_windows_gave_it() {
        for (path, want) in [
            (r"\\?\C:\a b\x.exe", r"C:\a b\x.exe"),
            (r"\\?\UNC\host\share\x", r"\\?\UNC\host\share\x"),
            ("/opt/x", "/opt/x"),
        ] {
            assert_eq!(plain(Path::new(path)), Path::new(want));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_program_finds_the_package() {
        let exe = package("link");
        let link = std::env::temp_dir().join(format!("lucid-packaged-link-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&exe, &link).expect("link");
        assert_eq!(found(&link), found(&exe));
        std::fs::remove_file(link).expect("cleanup");
    }
}
