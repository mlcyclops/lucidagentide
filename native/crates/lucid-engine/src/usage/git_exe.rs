// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The host's git, always by its absolute path (`hostGitPath` in `harness/runs/sandbox_exec.ts`): on Windows the
//! install roots where git lives without being on PATH, else PATH's `git`.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

use lucid_base::exe_path::{env_value, is_executable, is_fully_qualified, program_path};

/// What the Windows lookup asks the disk.
pub(crate) trait Disk {
    fn exists(&self, path: &str) -> bool;
    fn list(&self, folder: &str) -> Vec<String>;
}

struct Real;

impl Disk for Real {
    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn list(&self, folder: &str) -> Vec<String> {
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }
}

/// The git to run, or `None` when none is installed.
pub(crate) fn find(env: &HashMap<String, String>) -> Option<String> {
    let platform = if cfg!(windows) { "win32" } else { "linux" };
    if cfg!(windows)
        && let Some(root) = discover(env, &Real)
    {
        return Some(format!("{root}\\cmd\\git.exe"));
    }
    program_path("git", env, platform, is_executable)
}

/// `path.win32.join` of a root and more parts.
fn join(root: &str, parts: &[&str]) -> String {
    parts.iter().fold(
        root.trim_end_matches(['\\', '/']).to_owned(),
        |mut all, part| {
            all.push('\\');
            all.push_str(part);
            all
        },
    )
}

fn split_last(path: &str) -> Option<(&str, &str)> {
    path.rsplit_once(['\\', '/'])
}

/// `gitRootCandidates`: in lookup order. A `*` stands for a version folder.
fn candidates(env: &HashMap<String, String>) -> Vec<String> {
    let var = |name: &str| {
        env_value(env, name)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let mut out = Vec::new();
    for dir in var("PATH").unwrap_or_default().split(';') {
        if dir.is_empty() || !is_fully_qualified(dir, "win32") {
            continue;
        }
        let dir = dir.replace('/', "\\");
        let Some((parent, leaf)) = split_last(dir.trim_end_matches('\\')) else {
            continue;
        };
        if !(leaf.eq_ignore_ascii_case("cmd") || leaf.eq_ignore_ascii_case("bin")) {
            continue;
        }
        let root = match split_last(parent) {
            Some((above, leaf)) if leaf.eq_ignore_ascii_case("mingw64") => above,
            _ => parent,
        };
        out.push(root.to_owned());
    }
    if let Some(pf) = var("ProgramW6432").or_else(|| var("ProgramFiles")) {
        out.push(join(&pf, &["Git"]));
    }
    if let Some(pf) = var("ProgramFiles(x86)") {
        out.push(join(&pf, &["Git"]));
    }
    let profile = var("USERPROFILE");
    let local =
        var("LOCALAPPDATA").or_else(|| profile.as_ref().map(|p| join(p, &["AppData", "Local"])));
    if let Some(local) = &local {
        out.push(join(local, &["Programs", "Git"]));
        out.push(join(local, &["Programs", "MinGit"]));
    }
    if let Some(scoop) = var("SCOOP").or_else(|| profile.as_ref().map(|p| join(p, &["scoop"]))) {
        out.push(join(&scoop, &["apps", "git", "current"]));
        out.push(join(&scoop, &["apps", "mingit", "current"]));
    }
    if let Some(choco) =
        var("ChocolateyInstall").or_else(|| var("ProgramData").map(|p| join(&p, &["chocolatey"])))
    {
        out.push(join(&choco, &["lib", "git.portable", "tools"]));
        out.push(join(&choco, &["lib", "mingit", "tools"]));
    }
    if let Some(local) = &local {
        out.push(join(
            local,
            &["Microsoft", "WinGet", "Packages", "Git.MinGit_*"],
        ));
        out.push(join(
            local,
            &["GitHubDesktop", "app-*", "resources", "app", "git"],
        ));
    }
    out
}

/// `localeCompare` with `numeric: true`, as far as version folders need it: runs of digits by their value.
fn numeric(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let (na, nb) = (digits(a), digits(b));
        if na > 0 && nb > 0 {
            let (x, y) = (
                a[..na].trim_start_matches('0'),
                b[..nb].trim_start_matches('0'),
            );
            match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                Ordering::Equal => (a, b) = (&a[na..], &b[nb..]),
                other => return other,
            }
            continue;
        }
        let (mut ca, mut cb) = (a.chars(), b.chars());
        match (ca.next(), cb.next()) {
            (Some(x), Some(y)) => match x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()) {
                Ordering::Equal => (a, b) = (ca.as_str(), cb.as_str()),
                other => return other,
            },
            (x, y) => return x.is_some().cmp(&y.is_some()),
        }
    }
}

/// `discoverGitRoot`: the first candidate that really holds `cmd\git.exe`.
fn discover(env: &HashMap<String, String>, disk: &impl Disk) -> Option<String> {
    candidates(env).into_iter().find_map(|candidate| {
        let segments: Vec<&str> = candidate.split('\\').collect();
        let roots = match segments.iter().position(|s| s.contains('*')) {
            None => vec![candidate.clone()],
            Some(star) => {
                let parent = segments[..star].join("\\");
                let prefix = segments[star]
                    .split('*')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let mut names: Vec<String> = disk
                    .list(&parent)
                    .into_iter()
                    .filter(|n| n.to_ascii_lowercase().starts_with(&prefix))
                    .collect();
                names.sort_by(|a, b| numeric(b, a));
                names
                    .iter()
                    .map(|name| {
                        let mut parts = vec![name.as_str()];
                        parts.extend(&segments[star + 1..]);
                        join(&parent, &parts)
                    })
                    .collect()
            }
        };
        roots
            .into_iter()
            .find(|root| disk.exists(&join(root, &["cmd", "git.exe"])))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(&'static [&'static str]);

    impl Disk for Fake {
        fn exists(&self, path: &str) -> bool {
            self.0.contains(&path)
        }

        fn list(&self, folder: &str) -> Vec<String> {
            let prefix = format!("{folder}\\");
            self.0
                .iter()
                .filter_map(|p| p.strip_prefix(&prefix)?.split('\\').next())
                .map(str::to_owned)
                .collect()
        }
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn the_git_on_path_comes_before_the_default_places() {
        let env = env(&[
            ("Path", r"C:\x;D:\mine\mingw64\bin\"),
            ("ProgramFiles", r"C:\Program Files"),
        ]);
        let disk = Fake(&[r"D:\mine\cmd\git.exe", r"C:\Program Files\Git\cmd\git.exe"]);
        assert_eq!(discover(&env, &disk).as_deref(), Some(r"D:\mine"));
        assert_eq!(
            discover(&env, &Fake(&[r"C:\Program Files\Git\cmd\git.exe"])).as_deref(),
            Some(r"C:\Program Files\Git")
        );
    }

    #[test]
    fn of_several_versions_the_newest_that_holds_git_wins() {
        let env = env(&[("LOCALAPPDATA", r"C:\l")]);
        let disk = Fake(&[
            r"C:\l\GitHubDesktop\app-3.9.0\resources\app\git\cmd\git.exe",
            r"C:\l\GitHubDesktop\app-3.10.1\resources\app\git\cmd\git.exe",
            r"C:\l\GitHubDesktop\app-4.0.0\empty",
        ]);
        assert_eq!(
            discover(&env, &disk).as_deref(),
            Some(r"C:\l\GitHubDesktop\app-3.10.1\resources\app\git")
        );
        assert_eq!(discover(&env, &Fake(&[])), None);
    }
}
