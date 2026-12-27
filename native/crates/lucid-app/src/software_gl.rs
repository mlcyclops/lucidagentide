// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing on a Windows without OpenGL 2: a virtual machine, a remote desktop, no graphics driver. The Windows
//! package has Mesa's OpenGL in software for it, in a folder where Windows does not look by itself. When the window
//! cannot open for want of OpenGL, the app starts once more with [`FLAG`] and loads those files before anything
//! draws. Everywhere else they are never in memory. Numbers, also for wgpu: docs/parity/packaging.md.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Says that this start draws in software.
pub(crate) const FLAG: &str = "--software-drawing";

/// The file to load, when the package of the program `exe` has it. Asked of the folder alone: a package that cannot
/// start for another reason still needs its window to say so.
pub(crate) fn file(exe: &Path, platform: &str) -> Option<PathBuf> {
    let resources = crate::packaged::resources_of(exe, platform)?;
    let file = resources.join("software-gl").join("opengl32.dll");
    file.is_file().then_some(file)
}

/// The start in software after `result`, or `None`: the window did open or failed for another reason, there is no
/// file for it, or this start was the one in software.
pub(crate) fn second_start(
    result: &eframe::Result,
    file: Option<&Path>,
    exe: &Path,
    args: impl IntoIterator<Item = OsString>,
) -> Option<Command> {
    use eframe::Error;
    let no_opengl = matches!(
        result,
        Err(Error::OpenGL(_) | Error::Glutin(_) | Error::NoGlutinConfigs(..))
    );
    let args: Vec<_> = args.into_iter().collect();
    if !no_opengl || file.is_none() || asked(&args) {
        return None;
    }
    let mut cmd = Command::new(exe);
    cmd.args(args).arg(FLAG);
    Some(cmd)
}

/// Whether `args` ask for a start in software.
pub(crate) fn asked(args: &[OsString]) -> bool {
    args.iter().any(|a| a == OsStr::new(FLAG))
}

/// Loads `file` as this process's OpenGL. The program links `opengl32.dll` to be looked up at its first use
/// (`build.rs`), and Windows then takes the one that is loaded already. Only for the first lines of `main`.
#[cfg(windows)]
pub(crate) fn load(file: &Path) -> Result<(), libloading::Error> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    // Not Mesa's other drivers, which look for a graphics card, however this start came about.
    // SAFETY: `main` has started no thread yet that could read the environment.
    unsafe { std::env::set_var("GALLIUM_DRIVER", "llvmpipe") };
    // SAFETY: a library of this package; its start code asks nothing of the caller. The flag lets it find its
    // second file beside itself.
    let library = unsafe { Library::load_with_flags(file, LOAD_WITH_ALTERED_SEARCH_PATH) }?;
    // For as long as the process runs.
    std::mem::forget(library);
    Ok(())
}

/// Says in a box why there is no window: the program has no console on Windows.
#[cfg(windows)]
pub(crate) fn no_window(why: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("LUCID")
        .set_description(format!("LUCID could not open its window. {why}"))
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(result: &eframe::Result, file: Option<&str>, args: &[&str]) -> Option<Vec<String>> {
        let args = args.iter().map(OsString::from);
        let cmd = second_start(result, file.map(Path::new), Path::new("lucid-app"), args)?;
        Some(cmd.get_args().map(|a| a.display().to_string()).collect())
    }

    /// A start that fails before the window (a port, a missing runtime) has no `Launch`, and still has to find this.
    #[test]
    fn the_file_is_found_from_the_program_alone() {
        let dir = std::env::temp_dir().join(format!("lucid-software-gl-{}", std::process::id()));
        let exe = dir.join("lucid-app.exe");
        let gl = dir.join("resources").join("software-gl");
        std::fs::create_dir_all(&gl).unwrap();
        assert_eq!(file(&exe, "win32"), None, "a package without the file");
        std::fs::write(gl.join("opengl32.dll"), b"").unwrap();
        let found = file(&exe, "win32").expect("the file beside the program");
        assert!(
            found.ends_with("resources/software-gl/opengl32.dll"),
            "{found:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn no_opengl() -> eframe::Result {
        Err(eframe::Error::OpenGL(
            "egui_glow requires opengl 2.0+. ".to_owned().into(),
        ))
    }

    #[test]
    fn a_window_without_opengl_leads_to_one_start_in_software() {
        let first = start(&no_opengl(), Some("gl"), &["lucid://x"]);
        assert_eq!(first, Some(vec!["lucid://x".to_owned(), FLAG.to_owned()]));
        assert_eq!(start(&no_opengl(), Some("gl"), &["lucid://x", FLAG]), None);
    }

    #[test]
    fn nothing_starts_again_without_the_file_or_for_another_reason() {
        assert_eq!(start(&no_opengl(), None, &[]), None);
        assert_eq!(start(&Ok(()), Some("gl"), &[]), None);
        let other = Err(eframe::Error::AppCreation("no".into()));
        assert_eq!(start(&other, Some("gl"), &[]), None);
    }
}
