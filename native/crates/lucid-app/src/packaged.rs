// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An installed app: where its engine, Bun, omp and Python are, and that all of them are there. `cargo
//! xtask package` writes `resources/parts.json` with what a start needs; without that file this is a
//! source checkout. Nothing outside the package stands in for a part of it.

use std::path::{Path, PathBuf};

use lucid_shell::engine::launch::runtime_path;

/// The port that names the data folder of an installed Rust app (`LucidAgentIDE-5329`), next to the
/// released app's 5319: the two are then two instances, as with `LUCID_PORT`, and share what instances share
/// (`~/.omp`: sessions, settings, models). When the Rust app is the released one, this goes.
pub(crate) const PORT: &str = "5329";

/// The folders of an installed app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Package {
    /// `process.resourcesPath`.
    pub(crate) resources: PathBuf,
    /// The Bun of the package.
    pub(crate) bun: PathBuf,
    omp: PathBuf,
    python: PathBuf,
}

/// The package the program `exe` belongs to, or `None` in a source checkout.
///
/// # Errors
/// The user-facing reason when a part is missing, naming it.
pub(crate) fn find(exe: &Path, platform: &str) -> Result<Option<Package>, String> {
    // The menu entry or a link may lead here through a symlink.
    let exe = exe
        .canonicalize()
        .map_or_else(|_| exe.to_owned(), |p| plain(&p));
    let Some(dir) = exe.parent() else {
        return Ok(None);
    };
    let resources = if platform == "darwin" {
        dir.with_file_name("Resources")
    } else {
        dir.join("resources")
    };
    let record = resources.join("parts.json");
    let text = match std::fs::read_to_string(&record) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !resources.join("repo").is_dir() => {
            return Ok(None);
        }
        Err(e) => return Err(incomplete("its list of parts", &record, &e.to_string())),
    };
    let list: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| incomplete("its list of parts", &record, &e.to_string()))?;
    let needs = list["needs"]
        .as_object()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| incomplete("its list of parts", &record, "it names none"))?;
    for (path, what) in needs {
        let at = join(&resources, path);
        if let Err(e) = std::fs::metadata(&at) {
            return Err(incomplete(
                what.as_str().unwrap_or(path),
                &at,
                &e.to_string(),
            ));
        }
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
        resources,
    }))
}

fn incomplete(what: &str, at: &Path, why: &str) -> String {
    format!(
        "This installation of LUCID is incomplete: {what} cannot be read ({}: {why}). Install LUCID again.",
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

    /// How Bun starts the engine, from the repository folder. Windows packages have it as one file. No `.ts` or `.js`
    /// is a problem in a protected folder any more, as it was with the Bun of ADR-0260 (docs/parity/packaging.md).
    pub(crate) fn engine_args(&self) -> Vec<String> {
        let one = self.repo().join("desktop").join("dev.js").is_file();
        let file = if one {
            "desktop/dev.js"
        } else {
            "desktop/dev.ts"
        };
        vec!["run".to_owned(), file.to_owned()]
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
        for f in [&exe, &resources.join("repo/desktop/dev.ts")] {
            std::fs::write(f, "").expect("file");
        }
        let list = r#"{"needs":{"repo/desktop/dev.ts":"the engine"}}"#;
        std::fs::write(resources.join("parts.json"), list).expect("list");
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
    fn the_engine_starts_from_its_one_file_where_the_package_has_it() {
        let p = found(&package("one file"));
        assert_eq!(p.engine_args(), ["run", "desktop/dev.ts"]);
        std::fs::write(p.repo().join("desktop").join("dev.js"), "").expect("file");
        assert_eq!(p.engine_args(), ["run", "desktop/dev.js"]);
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
