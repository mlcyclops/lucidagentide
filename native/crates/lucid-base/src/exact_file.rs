// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Whether a path names the very file it says, for a file the user read the path of and allowed.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// `exactFile`, `desktop/chat_link.ts`: `path` is a file that no link or junction leads elsewhere. A mapped drive
/// (`N:`) is no redirect: only the way from its root on counts. Nor is another case of the letters on Windows, which
/// the same file answers to. `None` when it cannot be looked at.
#[must_use]
pub fn exact_file(path: &Path) -> Option<bool> {
    let top: PathBuf = path
        .components()
        .take_while(|c| !matches!(c, Component::Normal(_)))
        .collect();
    let rest = path.strip_prefix(&top).ok()?;
    let expected = top.canonicalize().ok()?.join(rest);
    let real = path.canonicalize().ok()?;
    let is_file = path.metadata().ok()?.is_file();
    Some(is_file && name(real) == name(expected))
}

fn name(path: PathBuf) -> OsString {
    match path.into_os_string() {
        name if cfg!(windows) => name.to_string_lossy().to_lowercase().into(),
        name => name,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// Runs `program` without a console window, and says whether it worked.
    #[cfg(windows)]
    fn run(program: &str, args: &[&str]) -> bool {
        use std::os::windows::process::CommandExt as _;
        let mut command = std::process::Command::new(program);
        command.args(args).creation_flags(0x0800_0000);
        command.output().expect("runs").status.success()
    }

    #[test]
    fn a_file_behind_a_link_is_not_the_one_the_path_names() {
        let dir = std::env::temp_dir().join(format!("lucid-exact-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("real")).expect("made");
        // The folder for temporary files can itself be behind a link.
        let dir = dir.canonicalize().expect("there");
        fs::write(dir.join("real/a.pdf"), "x").expect("written");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("real"), dir.join("moved")).expect("linked");
        #[cfg(windows)]
        {
            let plain = |name| {
                let path = dir.join(name);
                path.to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_owned()
            };
            assert!(run(
                "cmd",
                &["/c", "mklink", "/J", &plain("moved"), &plain("real")]
            ));
        }
        assert_eq!(exact_file(&dir.join("real/a.pdf")), Some(true));
        assert_eq!(exact_file(&dir.join("moved/a.pdf")), Some(false));
        assert_eq!(exact_file(&dir.join("real")), Some(false), "a folder");
        assert_eq!(exact_file(&dir.join("gone.pdf")), None);
        #[cfg(windows)]
        assert_eq!(exact_file(&dir.join("real/A.PDF")), Some(true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_mapped_drive_is_no_redirect() {
        let dir = std::env::temp_dir().join(format!("lucid-exact-drive-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("made");
        fs::write(dir.join("a.pdf"), "x").expect("written");
        let drive = ('Q'..='Z')
            .map(|l| format!("{l}:"))
            .find(|d| {
                !Path::new(&format!("{d}\\")).exists()
                    && run("subst", &[d, dir.to_str().expect("text")])
            })
            .expect("a free letter");
        let found = exact_file(Path::new(&format!("{drive}\\a.pdf")));
        assert!(run("subst", &[&drive, "/D"]));
        assert_eq!(found, Some(true));
        let _ = fs::remove_dir_all(&dir);
    }
}
