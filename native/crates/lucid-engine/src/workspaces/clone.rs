// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `git clone` into LUCID's folder for clones (`cloneWithToken` of `desktop/workspace.ts`). Which token goes with it
//! is decided before ([`lucid_workspace::clone_token::clone_plan`]).

use std::collections::{BTreeMap, HashMap};
use std::fs::Permissions;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use lucid_base::common_lock::group_lock;
use lucid_base::open_files::give_back;
use lucid_workspace::agent_folder::real_path;
use lucid_workspace::clone_token::{
    ClonePlan, Login, clone_command, clone_error_hint, git_saw_redirect, leftovers_note, redact,
    repo_name_from_url, same_repository, shown_address,
};
use sha2::{Digest as _, Sha256};

use crate::log::log;
use crate::usage::git_exe;

/// How long a clone into a folder waits for another one into it (`CLONE_WAIT_MS`).
const WAIT: Duration = Duration::from_secs(600);

/// How a clone ended.
pub(super) enum Cloned {
    /// The repository is in this folder, cloned now or before.
    Folder(String),
    /// With this sentence for the user.
    Failed(String),
    /// git stopped at a redirect of a request that carried a token.
    Redirected,
}

/// One `git clone`.
struct Git<'a> {
    program: String,
    env: &'a HashMap<String, String>,
    base: BTreeMap<String, String>,
    login: Option<&'a Login>,
    folder: &'a Path,
    dest: &'a str,
    /// The address asked for, as the clone's own config records it.
    asked: &'a str,
}

/// How one run of git ended.
enum Ran {
    /// The clone is in place.
    Done,
    /// With what git said, without the token.
    Said(String),
    /// With this sentence for the user.
    NotPlaced(String),
}

impl Git<'_> {
    fn command(&self) -> Command {
        let mut git = Command::new(&self.program);
        // The credentials of the app's start line included, as the engine's git has them; its tokens are not.
        git.env_clear().envs(self.env).stdin(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000);
        give_back(&mut git);
        git
    }

    /// git works in a folder of this call, beside the destination: a clone cut short is never taken for a finished
    /// one, and the destination is not touched until git has succeeded.
    fn clone(&self, url: &str) -> Result<Ran, String> {
        let name = self
            .folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let random = uuid::Uuid::new_v4().simple().to_string();
        let work = self.folder.with_file_name(format!(
            ".{name}.clone-{}",
            random.get(..12).unwrap_or(&random)
        ));
        if let Err(e) = std::fs::create_dir(&work) {
            return Ok(Ran::NotPlaced(format!(
                "The folder for this clone cannot be made: {e}"
            )));
        }
        // A private folder stays private while git fills its replacement; git needs the owner's rights.
        #[cfg(unix)]
        if let Some(mut held) = held(self.folder) {
            use std::os::unix::fs::PermissionsExt as _;
            held.set_mode(held.mode() | 0o700);
            let _ = std::fs::set_permissions(&work, held);
        }
        let ran = self.clone_in(url, &work);
        // Gone already when it was moved into place.
        let _ = std::fs::remove_dir_all(&work);
        ran
    }

    fn clone_in(&self, url: &str, work: &Path) -> Result<Ran, String> {
        let into = work
            .to_str()
            .ok_or("the folder for clones has no name in UTF-8")?;
        let (args, added) = clone_command(url, into, self.login, &self.base);
        let mut git = self.command();
        git.args(args)
            .envs(added)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdout(Stdio::null());
        if !is_web(url) && self.env.get("GIT_SSH_COMMAND").is_none_or(String::is_empty) {
            git.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        let ran = git
            .output()
            .map_err(|e| format!("git did not start: {e}"))?;
        if ran.status.success() {
            // For `reuse`. Without it the folder is still reused by its origin, so a failure here is not one of
            // the clone.
            let _ = self
                .command()
                .arg("--git-dir")
                .arg(work.join(".git"))
                .args(["config", "--local", "lucid.clonedFrom"])
                .arg(shown_address(self.asked))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            return Ok(self.move_into(work));
        }
        let said = String::from_utf8_lossy(&ran.stderr).replace(into, self.dest);
        Ok(Ran::Said(redact(&said, self.login)))
    }

    /// Puts a finished clone in place. Only an empty folder is removed for it. Windows can refuse for a moment (a
    /// virus scanner has a file open), so it is tried a few times.
    fn move_into(&self, work: &Path) -> Ran {
        let mode = held(self.folder);
        let mut attempt = 1;
        loop {
            let emptied = if self.folder.exists() {
                std::fs::remove_dir(self.folder)
            } else {
                Ok(())
            };
            let Err(e) = emptied.and_then(|()| std::fs::rename(work, self.folder)) else {
                if let Some(mode) = mode {
                    let _ = std::fs::set_permissions(self.folder, mode);
                }
                return Ran::Done;
            };
            if !is_free(self.folder) {
                return Ran::NotPlaced(taken(self.dest));
            }
            if attempt >= 5 {
                return Ran::NotPlaced(format!(
                    "The clone could not be moved into {}: {e}",
                    self.dest
                ));
            }
            std::thread::sleep(Duration::from_millis(100 * attempt));
            attempt += 1;
        }
    }

    /// A repository already in the folder is used again only when it is the repository asked for: by its origin (or
    /// its only remote, which git may name otherwise), or by the address recorded when it was cloned, which still
    /// matches after git followed a move.
    fn reuse(&self, url: &str) -> Result<Cloned, String> {
        let ran = self
            .command()
            .arg("--git-dir")
            .arg(self.folder.join(".git"))
            .args(["config", "--local", "--get-regexp"])
            .arg(r"^(remote\..*\.url|lucid\.clonedfrom)$")
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("git did not start: {e}"))?;
        let out = String::from_utf8_lossy(&ran.stdout);
        let mut set: BTreeMap<&str, &str> = out
            .lines()
            .filter(|_| ran.status.success())
            .filter_map(|line| line.split_once(' '))
            .map(|(key, value)| (key, value.trim()))
            .collect();
        let cloned_from = set.remove("lucid.clonedfrom");
        let only = (set.len() == 1).then(|| set.values().next()).flatten();
        let origin = set
            .get("remote.origin.url")
            .or(only)
            .copied()
            .filter(|o| !o.is_empty());
        if [origin, cloned_from]
            .into_iter()
            .flatten()
            .any(|had| same_repository(had, url))
        {
            return Ok(Cloned::Folder(self.dest.to_owned()));
        }
        let asked = shown_address(url);
        let holds = match origin {
            Some(origin) => format!(
                "This folder already holds a clone of {}, not of {asked}",
                shown_address(origin)
            ),
            None => format!(
                "This folder already holds a git repository with no origin, so it is not taken as a clone of {asked}"
            ),
        };
        Ok(Cloned::Failed(format!(
            "{holds}: {}. Move or delete it, then clone again.",
            self.dest
        )))
    }
}

/// The permissions of the empty folder a clone replaces, if there is one.
fn held(folder: &Path) -> Option<Permissions> {
    let found = folder.symlink_metadata().ok()?;
    found.is_dir().then(|| found.permissions())
}

fn is_web(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    url.starts_with("http://") || url.starts_with("https://")
}

/// True when a clone can land here: nothing, or an empty folder (a link is not one).
fn is_free(path: &Path) -> bool {
    match path.symlink_metadata() {
        Ok(found) => {
            found.is_dir() && std::fs::read_dir(path).is_ok_and(|mut held| held.next().is_none())
        }
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

fn taken(dest: &str) -> String {
    format!(
        "This folder already exists and is not a git repository, so a clone does not replace it: {dest}. Move or delete it, then clone again."
    )
}

/// The lock of one clone into `root/name`, the same name as `cloneLockName` of `desktop/workspace.ts` gives.
fn lock_name(root: &Path, name: &str) -> String {
    let real = root
        .to_str()
        .and_then(|r| real_path(r).ok())
        .map_or_else(|| root.to_path_buf(), Into::into);
    let place = real.join(name).to_string_lossy().to_lowercase();
    let hash = Sha256::digest(place.as_bytes());
    let first = hash.first_chunk::<8>().copied().unwrap_or_default();
    format!("clone-{:016x}", u64::from_be_bytes(first))
}

/// Clones what `plan` names, or finds it already there.
///
/// # Errors
/// git, or the lock, cannot be used at all.
pub(super) fn run(
    home: &Path,
    env: &HashMap<String, String>,
    plan: &ClonePlan,
    parent: Option<&Path>,
) -> Result<Cloned, String> {
    let name = repo_name_from_url(&plan.url);
    let root = parent.map_or_else(
        || home.join(".omp").join("lucid-workspaces"),
        Path::to_path_buf,
    );
    let folder = root.join(&name);
    let dest = folder
        .to_str()
        .ok_or("the folder for clones has no name in UTF-8")?;
    // git says what is wrong with a folder that cannot be made.
    let _ = std::fs::create_dir_all(&root);
    // Held to the end: another clone into this folder, of either engine, waits and then finds it whole.
    let lock = group_lock(&home.join(".omp"), &lock_name(&root, &name), WAIT)
        .map_err(|e| format!("the clone cannot be locked: {e}"))?;
    let Some(_lock) = lock else {
        let busy =
            "Another clone into this folder is still running. Try again when it has finished.";
        return Ok(Cloned::Failed(busy.to_owned()));
    };
    // Under the lock, so no folder of this name belongs to a clone that is still running.
    if let Some(note) = leftovers_note(&folder) {
        log(format_args!("{note}"));
    }
    let login = plan.token.login.as_ref();
    let git = Git {
        program: git_exe::find(env).ok_or("git is not installed")?,
        env,
        base: env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        login,
        folder: &folder,
        dest,
        asked: &plan.url,
    };
    if folder.join(".git").exists() {
        return git.reuse(&plan.url);
    }
    // What holds something and is no repository may be the user's: a clone never removes it.
    if !is_free(&folder) {
        return Ok(Cloned::Failed(taken(dest)));
    }
    let noted = |why: String| {
        Cloned::Failed(match &plan.token.note {
            Some(note) => format!("{note} {why}").trim().to_owned(),
            None => why,
        })
    };
    let said = match git.clone(&plan.url)? {
        Ran::Done => return Ok(Cloned::Folder(dest.to_owned())),
        Ran::NotPlaced(why) => return Ok(noted(why)),
        Ran::Said(said) => said,
    };
    // With a token attached git does not follow redirects.
    if login.is_some() && git_saw_redirect(&said) {
        // An address without ".git" that the server sends to its ".git" form: git itself tries that first.
        let lower = plan.url.to_ascii_lowercase();
        let end = lower.strip_suffix('/').unwrap_or(&lower);
        if end.strip_suffix(".git").is_none() {
            let dotted = format!("{}.git", plan.url.trim_end_matches('/'));
            if matches!(git.clone(&dotted)?, Ran::Done) {
                return Ok(Cloned::Folder(dest.to_owned()));
            }
        }
        return Ok(Cloned::Redirected);
    }
    Ok(noted(clone_error_hint(
        &said,
        login.is_some(),
        !is_web(&plan.url),
    )))
}
