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

/// The port that names the data folder of an installed Rust app (`LucidAgentIDE-5329`), next to the
/// released app's 5319: the two are then two instances, as with `LUCID_PORT`, and share what instances share
/// (`~/.omp`: sessions, settings, models). When the Rust app is the released one, this goes.
pub(crate) const PORT: &str = "5329";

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
    /// By the path from `resources`.
    needs: BTreeMap<String, Part>,
}

/// The folders of an installed app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Package {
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

/// What keeps an installed app, which runs beside an installed LUCID, to its own data folder `data` and `~/.omp`:
/// - `LUCID_JOB_TASK_OWNER`: one of several installs on the job list and without a `lucid` launcher, so it registers no
///   system task and no browser relay host and changes none of another install (`desktop/job_os_task.ts`,
///   `desktop/browser_relay_host.ts`);
/// - Bun keeps the files it has translated in the data folder, not in `~/.bun`.
pub(crate) fn beside_env(data: &Path) -> Vec<(String, String)> {
    [
        ("LUCID_JOB_TASK_OWNER", format!("rust:{}", data.display())),
        (
            "BUN_RUNTIME_TRANSPILER_CACHE_PATH",
            data.join("bun-cache").display().to_string(),
        ),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .into()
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
mod tests {
    use super::*;
    use crate::boot::platform;

    const ENGINE: &str = "the engine's text";

    /// A package in a folder with a blank and an umlaut. Returns the program.
    fn package(name: &str) -> PathBuf {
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

    fn found(exe: &Path) -> Package {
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
    fn what_bun_and_the_job_list_keep_goes_to_the_data_folder() {
        let data = Path::new("/home/u/.config/LucidAgentIDE-5329");
        let env = beside_env(data);
        let get = |k: &str| &env.iter().find(|(n, _)| n == k).expect(k).1;
        assert_eq!(
            get("LUCID_JOB_TASK_OWNER"),
            "rust:/home/u/.config/LucidAgentIDE-5329"
        );
        assert!(Path::new(get("BUN_RUNTIME_TRANSPILER_CACHE_PATH")).starts_with(data));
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
