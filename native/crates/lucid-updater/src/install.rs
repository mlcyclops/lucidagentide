// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What an install may do with a new version, by the word its package wrote to `resources/install-kind`,
//! and the little that keeps a way back.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
#[cfg(unix)]
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Downloaded, Error};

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

/// The `AppImage` the program `exe` runs from: `file` is `APPIMAGE` and `dir` is `APPDIR`, which the `AppImage`
/// runtime sets. Every program started from an `AppImage` inherits both, so they count only when `exe` lies in `dir`.
pub fn running_appimage(exe: &Path, file: Option<PathBuf>, dir: Option<&Path>) -> Option<PathBuf> {
    let dir = dir?.canonicalize().ok()?;
    file.filter(|_| exe.canonicalize().is_ok_and(|exe| exe.starts_with(dir)))
}

/// Why a Setup is not run over a computer that also has the MSI.
const MSI_BESIDE: &str = "This computer also has an MSI install of Lucid Agent, for all users, which the Setup would remove. So LUCID installs no update by itself: download the new .msi, or remove the MSI install in Windows Settings first.";

/// Where Windows lists the programs installed for all users.
const MACHINE_PROGRAMS: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

/// Whether an MSI of Lucid Agent (this one or the old app's) is installed for all users. The Setup removes it
/// (`installer.nsi`, `RemoveMsiIn`), so an update must not run it then. Always `false` off Windows.
// ponytail: a computer whose policy forbids reg.exe counts as having none; removing one still asks for an
// administrator.
pub fn msi_installed() -> bool {
    cfg!(windows) && listed(MACHINE_PROGRAMS)
}

/// Whether a program under the registry key `key` has exactly the MSI's display name.
fn listed(key: &str) -> bool {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut reg = Command::new(Path::new(&root).join(r"System32\reg.exe"));
    reg.args(["query", key, "/s", "/f", "LucidAgentIDE", "/d", "/e"]);
    lucid_base::child::run_bounded(reg, Duration::from_secs(10), 1 << 20)
        .is_ok_and(|done| names_msi(&String::from_utf8_lossy(&done.stdout)))
}

/// Whether `reg query`'s listing has the MSI's entry. The Setup's names its version too.
fn names_msi(listing: &str) -> bool {
    listing.lines().any(|line| {
        line.split_whitespace()
            .eq(["DisplayName", "REG_SZ", "LucidAgentIDE"])
    })
}

/// What the app of `kind` at `exe` may do. `appimage` is the [`running_appimage`]; `msi` is asked for a Setup
/// install and is [`msi_installed`].
pub fn plan(
    kind: InstallKind,
    exe: &Path,
    appimage: Option<&Path>,
    msi: impl FnOnce() -> bool,
) -> Plan {
    let by_hand = |how: &str| Plan::ByHand(how.to_owned());
    let unwritable = |folder: &Path| {
        Plan::ByHand(format!(
            "LUCID may not write to {}, so it cannot replace itself there. Download the new version and install it with the rights that folder needs.",
            folder.display()
        ))
    };
    match kind {
        InstallKind::Nsis => {
            if msi() {
                return by_hand(MSI_BESIDE);
            }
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

/// The end of the name an old `AppImage` is kept under.
const PREVIOUS: &str = "previous";
/// The start and the end of a stage's name.
const STAGE: (&str, &str) = (".lucid-update-", ".new");
/// How long a new `AppImage` has to show that it starts, and how often that is looked at.
#[cfg(unix)]
const START_LIMIT: Duration = Duration::from_mins(2);
#[cfg(unix)]
const START_POLL: Duration = Duration::from_millis(50);
/// A stage this old belongs to no running app.
// ponytail: by age, not by owner; an app whose close question stays open for a day fails to install and says so.
const STAGE_AGE: Duration = Duration::from_hours(24);

/// A new `AppImage` copied beside the running one, waiting for the one rename. Dropped before that, it goes.
#[derive(Debug)]
pub struct StagedAppImage {
    beside: PathBuf,
    running: PathBuf,
    file: PathBuf,
    kept: PathBuf,
}

impl StagedAppImage {
    /// Copies `new` beside the `running` one, checking it on the way, executable as `running` is, and has the copy
    /// show that it starts. What can fail for lack of room or rights, or on a system too old for the new version,
    /// fails here, while the window is still there to say so and `running` is the only file in its place.
    ///
    /// A `running` one that an update kept (`<name>.previous`) stays as it is: the new one takes the place of
    /// `<name>`, which the menu entry starts.
    ///
    /// # Errors
    ///
    /// When the folder cannot take the copy, `new` is not what was downloaded, or it does not start on this system;
    /// `running` is untouched.
    pub fn new(new: &Downloaded, running: &Path) -> Result<Self, Error> {
        let (file, kept) = if running.extension().is_some_and(|e| e == PREVIOUS) {
            (running.with_extension(""), running.to_owned())
        } else {
            let mut kept = running.as_os_str().to_owned();
            kept.push(".");
            kept.push(PREVIOUS);
            (running.to_owned(), kept.into())
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let name = format!(
            "{}{}-{}{}",
            STAGE.0,
            std::process::id(),
            now.map_or(0, |d| d.as_nanos()),
            STAGE.1
        );
        let beside = running.with_file_name(name);
        let disk = |source| Error::Disk {
            path: beside.clone(),
            source,
        };
        // A name that is there already, a link too, is refused.
        let mut to = std::fs::File::create_new(&beside).map_err(disk)?;
        let staged = Self {
            beside: beside.clone(),
            running: running.to_owned(),
            file,
            kept,
        };
        new.copy_checked(&mut to, &beside)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(running).map_err(disk)?.permissions();
            let mode = std::fs::Permissions::from_mode(mode.mode() | 0o111);
            to.set_permissions(mode).map_err(disk)?;
        }
        to.sync_all().map_err(disk)?;
        // A file open for writing cannot be run.
        drop(to);
        #[cfg(unix)]
        starts(&beside).map_err(Error::NoStart)?;
        Ok(staged)
    }

    /// Where the old one is after [`Self::replace_and_start`].
    pub fn kept(&self) -> &Path {
        &self.kept
    }

    /// Puts the new one in place with one rename, the old one kept as [`Self::kept`], and starts it.
    ///
    /// # Errors
    ///
    /// Why it could not, and the old `AppImage`, which is in its place again.
    pub fn replace_and_start(self) -> Result<(), (String, PathBuf)> {
        self.replace().map_err(|e| {
            let why = format!("{} could not be replaced ({e}).", self.file.display());
            (why, self.running.clone())
        })?;
        Command::new(&self.file).spawn().map(drop).map_err(|e| {
            let old = match std::fs::rename(&self.kept, &self.file) {
                Ok(()) => &self.file,
                Err(_) => &self.kept,
            };
            let why = format!("The new version could not be started ({e}).");
            (why, old.clone())
        })
    }

    fn replace(&self) -> io::Result<()> {
        if self.running == self.kept {
            return std::fs::rename(&self.beside, &self.file);
        }
        match std::fs::remove_file(&self.kept) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // A file system without hard links gets a copy.
        std::fs::hard_link(&self.file, &self.kept)
            .or_else(|_| std::fs::copy(&self.file, &self.kept).map(drop))
            .and_then(|()| std::fs::rename(&self.beside, &self.file))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&self.kept);
            })
    }

    /// Removes the stages an app that ended in the middle of an install left beside `running`.
    pub fn remove_old(running: &Path) {
        let entries = running.parent().and_then(|d| std::fs::read_dir(d).ok());
        for entry in entries.into_iter().flatten().flatten() {
            let stage = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(STAGE.0) && n.ends_with(STAGE.1));
            let old = || {
                let modified = entry.metadata().and_then(|m| m.modified());
                modified.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STAGE_AGE))
            };
            if stage && old() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Whether the program at `app` starts here: `--check-package` loads it, opens no window and ends with 0.
#[cfg(unix)]
fn starts(app: &Path) -> Result<(), String> {
    let mut command = Command::new(app);
    command
        .arg("--check-package")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let until = Instant::now() + START_LIMIT;
    let mut child = loop {
        match command.spawn() {
            // A program another thread is starting holds the file open for a moment.
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && Instant::now() < until => {
                std::thread::sleep(START_POLL);
            }
            child => break child.map_err(|e| e.to_string())?,
        }
    };
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => return Err(status.to_string()),
            None if Instant::now() < until => std::thread::sleep(START_POLL),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("it did not answer".to_owned());
            }
        }
    }
}

impl Drop for StagedAppImage {
    fn drop(&mut self) {
        // Gone already after a replace.
        let _ = std::fs::remove_file(&self.beside);
    }
}

/// How far the install of a [`Note`] came.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// It was begun.
    Installing,
    /// It failed, for this reason.
    Failed(String),
    /// The new version started, and has not reached its engine yet.
    Started,
    /// The user started the version before again, and was told so.
    WentBack,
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
    /// How far it came.
    pub step: Step,
}

impl Note {
    /// The note of an update from `from` to `to` that begins.
    pub fn new(from: impl Into<String>, to: impl Into<String>, kept: Option<PathBuf>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kept,
            step: Step::Installing,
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
            step: match text("step").as_deref() {
                Some("failed") => Step::Failed(text("why").unwrap_or_default()),
                Some("started") => Step::Started,
                Some("went-back") => Step::WentBack,
                _ => Step::Installing,
            },
        })
    }

    /// Writes the note to `updates`.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn write(&self, updates: &Path) -> io::Result<()> {
        std::fs::create_dir_all(updates)?;
        let (step, why) = match &self.step {
            Step::Installing => ("installing", None),
            Step::Failed(why) => ("failed", Some(why)),
            Step::Started => ("started", None),
            Step::WentBack => ("went-back", None),
        };
        let json = serde_json::json!({ "from": self.from, "to": self.to, "kept": self.kept, "step": step, "why": why });
        std::fs::write(Self::file(updates), json.to_string())
    }

    /// The version `to` runs: the note goes, and with it the replaced `AppImage`.
    pub fn done(updates: &Path) {
        if let Some(kept) = Self::read(updates).and_then(|n| n.kept)
            && kept.extension().is_some_and(|e| e == PREVIOUS)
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
    use crate::download::tests::downloaded;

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

    /// A new version that starts: a script that ends with 0, told apart by `mark`.
    fn app(mark: &str) -> String {
        format!("#!/bin/sh\n# {mark}\n")
    }

    #[test]
    fn the_appimage_is_replaced_and_the_old_one_kept_until_the_new_one_ran() {
        let dir = temp("swap");
        let (file, new, updates) = (dir.join("L.AppImage"), dir.join("new"), dir.join("updates"));
        std::fs::write(&file, "old").expect("write");
        std::fs::write(&new, app("new")).expect("write");
        let staged = StagedAppImage::new(&downloaded(&new), &file).expect("staged");
        assert_eq!(std::fs::read_to_string(&file).expect("old"), "old");
        staged.replace().expect("replaced");
        let kept = staged.kept().to_owned();
        drop(staged);
        assert_eq!(std::fs::read_to_string(&file).expect("new"), app("new"));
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
        let names = || std::fs::read_dir(&dir).expect("dir").count();
        std::fs::write(dir.join("new"), app("new")).expect("write");
        let new = downloaded(&dir.join("new"));
        drop(StagedAppImage::new(&new, &file).expect("staged"));
        assert_eq!(names(), 2);
        // A copy that is gone when it is needed.
        let staged = StagedAppImage::new(&new, &file).expect("staged");
        std::fs::remove_file(&staged.beside).expect("remove");
        let (why, old) = staged.replace_and_start().expect_err("no copy");
        assert!(why.contains("could not be replaced"), "{why}");
        assert_eq!(old, file);
        assert_eq!(names(), 2);
        // The file changed after the download.
        std::fs::write(&new.path, "bad").expect("write");
        let got = StagedAppImage::new(&new, &file);
        assert!(matches!(got, Err(Error::Mismatch)), "{got:?}");
        assert_eq!(names(), 1, "neither the copy nor the changed file stays");
        let got = StagedAppImage::new(&new, &file);
        assert!(matches!(got, Err(Error::Gone)), "{got:?}");
        assert_eq!(std::fs::read_to_string(&file).expect("old"), "old");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    /// A system too old for the new version refuses it like this: the program loader ends with an error.
    #[cfg(unix)]
    #[test]
    fn a_new_version_that_does_not_start_here_takes_no_place() {
        let dir = temp("too-new");
        let (file, new) = (dir.join("L.AppImage"), dir.join("new"));
        std::fs::write(&file, "old").expect("write");
        for bad in ["#!/bin/sh\nexit 1\n", "no program"] {
            std::fs::write(&new, bad).expect("write");
            let got = StagedAppImage::new(&downloaded(&new), &file);
            assert!(matches!(got, Err(Error::NoStart(_))), "{bad}: {got:?}");
            assert_eq!(std::fs::read_to_string(&file).expect("old"), "old");
            assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 2);
        }
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    /// The copy started when it was staged, and no longer can.
    #[cfg(unix)]
    #[test]
    fn a_new_version_that_cannot_be_started_gives_the_place_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp("no-start");
        let (file, new) = (dir.join("L.AppImage"), dir.join("new"));
        std::fs::write(&file, "old").expect("write");
        std::fs::write(&new, app("new")).expect("write");
        let staged = StagedAppImage::new(&downloaded(&new), &file).expect("staged");
        std::fs::set_permissions(&staged.beside, std::fs::Permissions::from_mode(0o644))
            .expect("chmod");
        let (why, old) = staged.replace_and_start().expect_err("not executable");
        assert!(why.contains("could not be started"), "{why}");
        assert_eq!(old, file);
        assert_eq!(std::fs::read_to_string(&file).expect("old"), "old");
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 2);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn from_a_kept_appimage_the_new_one_takes_the_place_the_menu_starts() {
        let dir = temp("from-kept");
        let (file, kept) = (dir.join("L.AppImage"), dir.join("L.AppImage.previous"));
        for (at, text) in [
            (&file, "broken"),
            (&kept, "good"),
            (&dir.join("new"), &app("new")),
        ] {
            std::fs::write(at, text).expect("write");
        }
        let staged = StagedAppImage::new(&downloaded(&dir.join("new")), &kept).expect("staged");
        assert_eq!(staged.kept(), kept);
        staged.replace().expect("replaced");
        assert_eq!(std::fs::read_to_string(&file).expect("new"), app("new"));
        assert_eq!(std::fs::read_to_string(&kept).expect("kept"), "good");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn only_a_stage_nobody_waits_for_is_removed() {
        let dir = temp("old-stages");
        let day = |n: u64| SystemTime::now() - Duration::from_secs(n * 86_400);
        for (name, at) in [
            (".lucid-update-1-1.new", day(2)),
            (".lucid-update-2-2.new", day(0)),
            ("L.AppImage", day(9)),
        ] {
            let file = std::fs::File::create(dir.join(name)).expect("file");
            file.set_modified(at).expect("time");
        }
        StagedAppImage::remove_old(&dir.join("L.AppImage"));
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        left.sort();
        assert_eq!(left, [".lucid-update-2-2.new", "L.AppImage"]);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn two_stages_beside_one_appimage_leave_each_other_and_a_link_alone() {
        let dir = temp("stages");
        let (file, new, other) = (dir.join("L.AppImage"), dir.join("new"), dir.join("other"));
        for (at, text) in [(&file, "old"), (&new, &app("new")), (&other, "other")] {
            std::fs::write(at, text).expect("write");
        }
        let new = downloaded(&new);
        let first = StagedAppImage::new(&new, &file).expect("first");
        drop(StagedAppImage::new(&new, &file).expect("second"));
        first.replace().expect("replaced");
        // A link where the old one is to be kept.
        let kept = first.kept();
        std::fs::remove_file(kept).expect("remove");
        std::os::unix::fs::symlink(&other, kept).expect("link");
        let again = StagedAppImage::new(&new, &file).expect("again");
        again.replace().expect("replaced again");
        assert_eq!(std::fs::read_to_string(&other).expect("other"), "other");
        assert_eq!(std::fs::read_to_string(&file).expect("app"), app("new"));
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
        let got = plan(InstallKind::Appimage, exe, Some(&file), || false);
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

    /// `reg query`'s answer for the MSI's entry, and for the Setup's beside it.
    #[test]
    fn only_the_msis_entry_counts_as_an_msi() {
        let listing = |name: &str| {
            format!(
                "\r\n{MACHINE_PROGRAMS}\\{{0A1B}}\r\n    DisplayName    REG_SZ    {name}\r\n\r\nEnd of search: 1 match(es) found.\r\n"
            )
        };
        assert!(names_msi(&listing("LucidAgentIDE")));
        assert!(!names_msi(&listing("LucidAgentIDE 2.8.4")));
        assert!(!names_msi("End of search: 0 match(es) found.\r\n"));
    }

    /// The real `reg.exe`, on a key of this test's own.
    #[cfg(windows)]
    #[test]
    fn a_program_is_found_in_the_registry_by_the_msis_name() {
        let key = format!(r"HKCU\Software\lucid-updater-test-{}", std::process::id());
        let entry = format!(r"{key}\entry");
        let reg = |args: &[&str]| Command::new("reg").args(args).output().expect("reg");
        let named = |name: &str| {
            reg(&["add", &entry, "/v", "DisplayName", "/d", name, "/f"]);
            listed(&key)
        };
        let (none, setup, msi) = (
            listed(&key),
            named("LucidAgentIDE 2.8.4"),
            named("LucidAgentIDE"),
        );
        reg(&["delete", &key, "/f"]);
        assert_eq!((none, setup, msi), (false, false, true));
    }

    #[test]
    fn a_setup_install_beside_an_msi_does_not_update_itself() {
        let exe = temp("msi-beside").join("lucid.exe");
        let got = plan(InstallKind::Nsis, &exe, None, || true);
        assert!(
            matches!(&got, Plan::ByHand(how) if how == MSI_BESIDE),
            "{got:?}"
        );
        // No other kind asks: a Setup replaces nothing for them.
        for kind in [InstallKind::Msi, InstallKind::Deb, InstallKind::Appimage] {
            plan(kind, &exe, None, || panic!("{kind:?} asked for the MSI"));
        }
        std::fs::remove_dir_all(exe.parent().expect("folder")).expect("cleanup");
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
        let by_hand = plan(InstallKind::Nsis, &exe, None, || false);
        assert!(
            matches!(&by_hand, Plan::ByHand(how) if how.contains("without a signature")),
            "{by_hand:?}"
        );
        std::fs::copy(signed, &exe).expect("copy");
        assert_eq!(
            plan(InstallKind::Nsis, &exe, None, || false),
            Plan::Nsis { publisher }
        );
        std::fs::remove_dir_all(dir).expect("cleanup");
    }
}
