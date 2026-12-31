// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What an install may do with a new version, by the word its package wrote to `resources/install-kind`,
//! and the little that keeps a way back.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// How the app was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InstallKind {
    /// The Windows Setup.
    Nsis,
    /// The Windows MSI.
    Msi,
    /// The macOS zip (also what the Homebrew cask installs).
    MacZip,
    /// The `AppImage`.
    Appimage,
    /// The Debian package.
    Deb,
    /// The RPM package.
    Rpm,
    /// An unpacked folder.
    Folder,
}

impl InstallKind {
    /// The word of `resources/install-kind`; a missing file or an unknown word is a folder.
    pub fn read(resources: &Path) -> Self {
        let word = std::fs::read_to_string(resources.join("install-kind")).unwrap_or_default();
        match word.trim() {
            "nsis" => Self::Nsis,
            "msi" => Self::Msi,
            "mac-zip" => Self::MacZip,
            "appimage" => Self::Appimage,
            "deb" => Self::Deb,
            "rpm" => Self::Rpm,
            _ => Self::Folder,
        }
    }
}

/// What this install does with a new version.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Plan {
    /// Download the Setup and run it, when it is signed by `publisher`.
    Nsis {
        /// Who signed the running program.
        publisher: String,
    },
    /// Download the `AppImage` and put it in `file`'s place.
    Appimage {
        /// The `AppImage` that runs.
        file: PathBuf,
    },
    /// The app installs nothing; how a person does.
    ByHand(String),
}

/// What the app of `kind` at `exe` may do. `appimage` is the `APPIMAGE` the `AppImage` runtime sets.
pub fn plan(kind: InstallKind, exe: &Path, appimage: Option<&Path>) -> Plan {
    let by_hand = |how: &str| Plan::ByHand(how.to_owned());
    let unwritable = |folder: &Path| {
        Plan::ByHand(format!(
            "LUCID may not write to {}, so it cannot replace itself there. Download the new version and install it with the rights that folder needs.",
            folder.display()
        ))
    };
    match kind {
        InstallKind::Nsis => {
            let folder = exe.parent().unwrap_or(exe);
            if !may_write(folder) {
                return unwritable(folder);
            }
            signed_by(exe)
        }
        InstallKind::Appimage => {
            let Some(file) = appimage.filter(|f| f.is_file()) else {
                return by_hand("Download the new AppImage and start it instead of this one.");
            };
            let folder = file.parent().unwrap_or(file);
            if !may_write(folder) {
                return unwritable(folder);
            }
            Plan::Appimage {
                file: file.to_owned(),
            }
        }
        InstallKind::MacZip => by_hand(
            "Installed with Homebrew: run `brew upgrade --cask lucidagentide`. Else download the new version and move it into Applications.",
        ),
        InstallKind::Deb => by_hand(
            "Your package manager owns this install. Download the new .deb and install it: sudo apt install ./<file>.deb",
        ),
        InstallKind::Rpm => by_hand(
            "Your package manager owns this install. Download the new .rpm and install it: sudo dnf install ./<file>.rpm",
        ),
        InstallKind::Msi => by_hand(
            "This install came from an MSI. Your organization may roll the new one out; else download the new .msi and run it.",
        ),
        InstallKind::Folder => {
            by_hand("Download the new version, close LUCID and unpack it in place of this folder.")
        }
    }
}

/// Whether a file can be made in `folder`.
fn may_write(folder: &Path) -> bool {
    let probe = folder.join(format!(".lucid-write-{}", std::process::id()));
    let made = std::fs::File::create_new(&probe).is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

#[cfg(windows)]
fn signed_by(exe: &Path) -> Plan {
    match crate::signature::signer(exe) {
        Ok(Some(publisher)) => Plan::Nsis { publisher },
        Ok(None) => Plan::ByHand(
            "This is a build without a signature, so it installs no update by itself. Download the new Setup and run it.".to_owned(),
        ),
        Err(why) => Plan::ByHand(format!(
            "{why} So LUCID installs no update by itself. Download the new Setup and run it."
        )),
    }
}

#[cfg(not(windows))]
fn signed_by(_: &Path) -> Plan {
    Plan::ByHand("A Windows Setup runs on Windows only.".to_owned())
}

/// The command that runs the Setup at `setup`, silently, and starts the app again: what electron-updater
/// passes, so the same Setup takes over from the old app. It is checked first.
///
/// # Errors
///
/// What to tell the user, when the file is not signed by `publisher`.
pub fn nsis_command(setup: &Path, publisher: &str) -> Result<Command, String> {
    #[cfg(windows)]
    {
        match crate::signature::signer(setup) {
            Ok(Some(signer)) if signer == publisher => {
                let mut command = Command::new(setup);
                command.args(["--updated", "/S", "--force-run"]);
                Ok(command)
            }
            Ok(Some(_)) => Err("The downloaded Setup is signed by another publisher than this app, so it was not opened.".to_owned()),
            Ok(None) => Err("The downloaded Setup is not signed, so it was not opened.".to_owned()),
            Err(why) => Err(format!("{why} So it was not opened.")),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = publisher;
        Err(format!("{} runs on Windows only.", setup.display()))
    }
}

/// A new `AppImage` copied beside the running one, waiting for the one rename. Dropped before that, it goes.
#[derive(Debug)]
pub struct StagedAppImage {
    beside: PathBuf,
    file: PathBuf,
}

impl StagedAppImage {
    /// Copies `new` beside `file`, executable as `file` is. What can fail for lack of room or rights fails
    /// here, while the window is still there to say so.
    ///
    /// # Errors
    ///
    /// When the folder cannot take the copy; `file` is untouched.
    pub fn new(new: &Path, file: &Path) -> io::Result<Self> {
        let staged = Self {
            beside: file.with_file_name(".lucid-update.new"),
            file: file.to_owned(),
        };
        std::fs::copy(new, &staged.beside)?;
        // Windows flushes a file only through a handle that may write; so before the mode, which may not.
        std::fs::File::options()
            .write(true)
            .open(&staged.beside)?
            .sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(file)?.permissions().mode();
            let mode = std::fs::Permissions::from_mode(mode | 0o111);
            std::fs::set_permissions(&staged.beside, mode)?;
        }
        Ok(staged)
    }

    /// Where [`Self::replace`] keeps the old one.
    pub fn kept(&self) -> PathBuf {
        let mut name = self.file.as_os_str().to_owned();
        name.push(".previous");
        name.into()
    }

    /// Puts the new one in place with one rename and keeps the old one as [`Self::kept`].
    ///
    /// # Errors
    ///
    /// When the folder cannot be written; the running `AppImage` is then as it was.
    pub fn replace(&self) -> io::Result<()> {
        let kept = self.kept();
        match std::fs::remove_file(&kept) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // A file system without hard links gets a copy.
        if std::fs::hard_link(&self.file, &kept).is_err() {
            std::fs::copy(&self.file, &kept)?;
        }
        std::fs::rename(&self.beside, &self.file)
    }
}

impl Drop for StagedAppImage {
    fn drop(&mut self) {
        // Gone already after a replace.
        let _ = std::fs::remove_file(&self.beside);
    }
}

/// What an install leaves for the next start, until the new version has once reached its engine.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Note {
    /// The version that installed.
    pub from: String,
    /// The version it installed.
    pub to: String,
    /// The file that brings `from` back: the old `AppImage`, or its Setup.
    pub kept: Option<PathBuf>,
}

impl Note {
    /// The note of an update from `from` to `to`.
    pub fn new(from: impl Into<String>, to: impl Into<String>, kept: Option<PathBuf>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kept,
        }
    }

    fn file(updates: &Path) -> PathBuf {
        updates.join("installed.json")
    }

    /// The note in `updates`, if an update left one that reads.
    pub fn read(updates: &Path) -> Option<Self> {
        let text = std::fs::read(Self::file(updates)).ok()?;
        let json: serde_json::Value = serde_json::from_slice(&text).ok()?;
        let text = |key: &str| json.get(key)?.as_str().map(str::to_owned);
        Some(Self {
            from: text("from")?,
            to: text("to")?,
            kept: text("kept").map(PathBuf::from),
        })
    }

    /// Writes the note to `updates`.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn write(&self, updates: &Path) -> io::Result<()> {
        std::fs::create_dir_all(updates)?;
        let json = serde_json::json!({ "from": self.from, "to": self.to, "kept": self.kept });
        std::fs::write(Self::file(updates), json.to_string())
    }

    /// The version `to` runs: the note goes, and with it the replaced `AppImage`.
    pub fn done(updates: &Path) {
        if let Some(kept) = Self::read(updates).and_then(|n| n.kept)
            && kept.extension().is_some_and(|e| e == "previous")
        {
            let _ = std::fs::remove_file(kept);
        }
        Self::forget(updates);
    }

    /// The note goes; the files it names stay, for one of them may be what runs.
    pub fn forget(updates: &Path) {
        let _ = std::fs::remove_file(Self::file(updates));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lucid-updater-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_missing_or_unknown_word_is_a_folder() {
        let dir = temp("kind");
        assert_eq!(InstallKind::read(&dir), InstallKind::Folder);
        for (word, kind) in [
            ("nsis\n", InstallKind::Nsis),
            ("appimage\r\n", InstallKind::Appimage),
            ("snap", InstallKind::Folder),
        ] {
            std::fs::write(dir.join("install-kind"), word).expect("write");
            assert_eq!(InstallKind::read(&dir), kind, "{word:?}");
        }
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn the_appimage_is_replaced_and_the_old_one_kept_until_the_new_one_ran() {
        let dir = temp("swap");
        let (file, new, updates) = (dir.join("L.AppImage"), dir.join("new"), dir.join("updates"));
        std::fs::write(&file, "old").expect("write");
        std::fs::write(&new, "new").expect("write");
        let staged = StagedAppImage::new(&new, &file).expect("staged");
        assert_eq!(std::fs::read_to_string(&file).expect("old"), "old");
        staged.replace().expect("replaced");
        let kept = staged.kept();
        drop(staged);
        assert_eq!(std::fs::read_to_string(&file).expect("new"), "new");
        assert_eq!(std::fs::read_to_string(&kept).expect("old"), "old");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&file).expect("meta").permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        let note = Note::new("1.0.0", "1.1.0", Some(kept.clone()));
        note.write(&updates).expect("note");
        assert_eq!(Note::read(&updates), Some(note.clone()));
        Note::forget(&updates);
        assert!(kept.exists() && Note::read(&updates).is_none());
        note.write(&updates).expect("note");
        Note::done(&updates);
        assert!(!kept.exists() && Note::read(&updates).is_none());
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn a_stage_that_fails_or_is_dropped_leaves_the_folder_as_it_was() {
        let dir = temp("swap-fail");
        let file = dir.join("L.AppImage");
        std::fs::write(&file, "old").expect("write");
        assert!(StagedAppImage::new(&dir.join("not-there"), &file).is_err());
        std::fs::write(dir.join("new"), "new").expect("write");
        drop(StagedAppImage::new(&dir.join("new"), &file).expect("staged"));
        assert_eq!(std::fs::read_to_string(&file).expect("old"), "old");
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 2);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_the_app_may_not_write_gets_no_install() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp("read-only");
        let file = dir.join("L.AppImage");
        std::fs::write(&file, "old").expect("write");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        let exe = Path::new("/tmp/.mount_x/lucid-app");
        let got = plan(InstallKind::Appimage, exe, Some(&file));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        // Root writes anywhere.
        if is_root() {
            return;
        }
        assert!(
            matches!(&got, Plan::ByHand(why) if why.contains("may not write")),
            "{got:?}"
        );
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    fn is_root() -> bool {
        std::fs::metadata("/proc/self").is_ok_and(|m| {
            use std::os::unix::fs::MetadataExt as _;
            m.uid() == 0
        })
    }

    /// A signed and an unsigned program that are there on GitHub's Windows runners.
    #[cfg(windows)]
    #[test]
    fn a_setup_runs_only_when_its_publisher_is_the_running_apps() {
        let signed = [
            r"C:\Program Files\nodejs\node.exe",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
        ]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .expect("node.exe or pwsh.exe is installed");
        let unsigned = std::env::current_exe().expect("exe");
        let publisher = crate::signature::signer(signed)
            .expect("valid")
            .expect("signed");
        let command = nsis_command(signed, &publisher).expect("same publisher");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["--updated", "/S", "--force-run"]);
        let other = nsis_command(signed, "CN=Somebody Else").expect_err("another publisher");
        assert!(other.contains("another publisher"), "{other}");
        let none = nsis_command(&unsigned, &publisher).expect_err("unsigned");
        assert!(none.contains("not signed"), "{none}");

        // A running program without a signature installs nothing by itself.
        let dir = temp("unsigned");
        let exe = dir.join("lucid.exe");
        std::fs::copy(&unsigned, &exe).expect("copy");
        let by_hand = plan(InstallKind::Nsis, &exe, None);
        assert!(
            matches!(&by_hand, Plan::ByHand(how) if how.contains("without a signature")),
            "{by_hand:?}"
        );
        std::fs::copy(signed, &exe).expect("copy");
        assert_eq!(
            plan(InstallKind::Nsis, &exe, None),
            Plan::Nsis { publisher }
        );
        std::fs::remove_dir_all(dir).expect("cleanup");
    }
}
