// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Linux packages: a tar.gz with `install.sh`, and for a release an `AppImage`, a deb and an rpm.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_base::version::APP_VERSION;

use super::{Result, Staged, copy, fetch, glibc, icons, run};

/// The released Electron app's package, command, menu entry and icon name.
const PACKAGE: &str = "lucidagentide-desktop";

/// A tool of a release's packages: address and SHA-256 (the `digest` GitHub gives for the release's file).
type Pin = (&'static str, &'static str);

const NFPM: Pin = (
    "https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_x86_64.tar.gz",
    "494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15",
);
const APPIMAGETOOL: Pin = (
    "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
    "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0",
);
/// What an `AppImage` starts with. Without `--runtime-file` appimagetool downloads whatever is newest.
const RUNTIME: Pin = (
    "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
    "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
);

/// The app's folder with `install.sh`, as `name` in the work folder.
pub(super) fn tarball(staged: &Staged<'_>, name: &str) -> Result<PathBuf> {
    staged.mark("folder")?;
    copy(
        &staged.repo.join("native/packaging/linux/install.sh"),
        &staged.folder.join("install.sh"),
    )?;
    copy(
        &staged.repo.join("native/packaging/icon.svg"),
        &staged.folder.join("icon.svg"),
    )?;
    let file = staged.work.join(name);
    let folder = staged.folder.file_name().ok_or("the app has no folder")?;
    run(Command::new("tar")
        .args(["--owner=0", "--group=0", "-czf"])
        .arg(&file)
        .arg("-C")
        .arg(staged.work)
        .arg(folder))?;
    Ok(file)
}

/// A release's packages: the `AppImage`, the deb and the rpm, under the names the released app's have.
pub(super) fn packages(staged: &Staged<'_>) -> Result<Vec<PathBuf>> {
    if !cfg!(target_arch = "x86_64") {
        return Err("a Linux release is packed on x86_64 only".to_owned());
    }
    // The tools run in other folders, and `CARGO_TARGET_DIR` may be a relative path.
    let absolute = |p: &Path| std::path::absolute(p).map_err(|e| format!("{}: {e}", p.display()));
    let work = absolute(staged.work)?;
    let folder = absolute(staged.folder)?;
    glibc::check(&folder)?;
    let files = absolute(staged.scratch)?.join("linux");
    let icons_dir = files.join("icons");
    fs::create_dir_all(&icons_dir).map_err(|e| format!("{}: {e}", icons_dir.display()))?;

    let tools = work.with_file_name("package-tools");
    let get = |(url, sha256): Pin| {
        let name = url.rsplit('/').next().unwrap_or(url);
        fetch::pinned(url, sha256, &tools, name)
    };
    run(Command::new("tar")
        .arg("-xzf")
        .arg(get(NFPM)?)
        .arg("-C")
        .arg(&files)
        .arg("nfpm"))?;
    let appimagetool = get(APPIMAGETOOL)?;
    run(Command::new("chmod").arg("+x").arg(&appimagetool))?;
    let runtime = get(RUNTIME)?;

    let packaging = staged.repo.join("native/packaging/linux");
    let entry = format!("{PACKAGE}.desktop");
    copy(&packaging.join(&entry), &files.join(&entry))?;
    for size in [16, 24, 32, 48, 64, 128, 256, 512] {
        let file = icons_dir.join(format!("{size}.png"));
        fs::write(&file, icons::png(staged.repo, size)?)
            .map_err(|e| format!("{}: {e}", file.display()))?;
    }

    let appimage = work.join("LucidAgent-x86_64.AppImage");
    let deb = work.join(format!("{PACKAGE}_{APP_VERSION}_amd64.deb"));
    let rpm = work.join(format!("{PACKAGE}-{APP_VERSION}.x86_64.rpm"));
    for (kind, file) in [("deb", &deb), ("rpm", &rpm)] {
        staged.mark(kind)?;
        plain_modes(&[&folder, &files])?;
        run(Command::new(files.join("nfpm"))
            .args(["package", "--config", "nfpm.yaml", "--packager", kind])
            .arg("--target")
            .arg(file)
            .env("APP", &folder)
            .env("FILES", &files)
            .env("VERSION", APP_VERSION)
            .current_dir(&packaging))?;
    }

    // Last: what an AppImage has at its top is added to the app's folder, which the other two install.
    staged.mark("appimage")?;
    // The app finds its resources from where its program really is, so a link starts it, arguments and all.
    run(Command::new("ln")
        .args(["-sfn", PACKAGE])
        .arg(folder.join("AppRun")))?;
    let menu = fs::read_to_string(files.join(&entry)).map_err(|e| format!("{entry}: {e}"))?;
    fs::write(folder.join(&entry), menu.replace("/opt/LucidAgentIDE/", ""))
        .map_err(|e| format!("{entry}: {e}"))?;
    copy(
        &icons_dir.join("256.png"),
        &folder.join(format!("{PACKAGE}.png")),
    )?;
    plain_modes(&[&folder])?;
    run(Command::new(&appimagetool)
        .args(["--no-appstream", "--runtime-file"])
        .arg(&runtime)
        .arg(&folder)
        .arg(&appimage)
        // The tool is an AppImage itself, and a build machine may have no FUSE.
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .env("ARCH", "x86_64")
        .env("VERSION", APP_VERSION))?;
    Ok(vec![appimage, deb, rpm])
}

/// The same rights in every package, whatever the build machine's umask is: everybody may read a file, open a folder
/// and run a program, only the owner may change them.
fn plain_modes(folders: &[&Path]) -> Result<()> {
    run(Command::new("chmod")
        .args(["-R", "u=rwX,go=rX"])
        .args(folders))
}
