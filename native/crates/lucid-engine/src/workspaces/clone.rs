// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `git clone` into LUCID's folder for clones (`cloneWithToken` of `desktop/workspace.ts`). Which token goes with it
//! is decided before ([`lucid_workspace::clone_token::clone_plan`]).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use lucid_base::common_lock::group_lock;
use lucid_workspace::agent_folder::real_path;
use lucid_workspace::clone_token::{
    ClonePlan, clone_command, clone_error_hint, git_saw_redirect, redact, repo_name_from_url,
};
use sha2::{Digest as _, Sha256};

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
    token: Option<&'a str>,
    dest: &'a str,
}

impl Git<'_> {
    /// Clones `url`, or gives what git said, without the token. What a failed try left without a repository is taken
    /// away.
    fn clone(&self, url: &str) -> Result<Result<(), String>, String> {
        let (args, added) = clone_command(url, self.dest, self.token, &self.base);
        let mut git = Command::new(&self.program);
        git.args(args)
            // The credentials of the app's start line included, as the engine's git has them; its tokens are not.
            .env_clear()
            .envs(self.env)
            .envs(added)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        if !is_web(url) && self.env.get("GIT_SSH_COMMAND").is_none_or(String::is_empty) {
            git.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000);
        let ran = git
            .output()
            .map_err(|e| format!("git did not start: {e}"))?;
        if ran.status.success() {
            return Ok(Ok(()));
        }
        let dest = Path::new(self.dest);
        if dest.exists() && !dest.join(".git").exists() {
            remove(dest);
        }
        Ok(Err(redact(
            &String::from_utf8_lossy(&ran.stderr),
            self.token,
        )))
    }
}

fn is_web(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    url.starts_with("http://") || url.starts_with("https://")
}

/// `rmSync(path, { recursive: true, force: true })`, as far as it goes.
fn remove(path: &Path) {
    let folder = path.symlink_metadata().is_ok_and(|m| m.is_dir());
    let _ = if folder {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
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
) -> Result<Cloned, String> {
    let name = repo_name_from_url(&plan.url);
    let root = home.join(".omp").join("lucid-workspaces");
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
    if folder.join(".git").exists() {
        return Ok(Cloned::Folder(dest.to_owned()));
    }
    // What holds something and is no repository may be the user's: a clone never removes it. git takes an empty folder.
    if folder.exists() && std::fs::read_dir(&folder).map_or(true, |mut held| held.next().is_some())
    {
        return Ok(Cloned::Failed(format!(
            "This folder already exists and is not a git repository, so a clone does not replace it: {dest}. Move or delete it, then clone again."
        )));
    }
    let token = plan.token.token.as_deref();
    let git = Git {
        program: git_exe::find(env).ok_or("git is not installed")?,
        env,
        base: env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        token,
        dest,
    };
    let Err(said) = git.clone(&plan.url)? else {
        return Ok(Cloned::Folder(dest.to_owned()));
    };
    // With a token attached git does not follow redirects.
    if token.is_some() && git_saw_redirect(&said) {
        // An address without ".git" that the server sends to its ".git" form: git itself tries that first.
        let lower = plan.url.to_ascii_lowercase();
        let end = lower.strip_suffix('/').unwrap_or(&lower);
        if end.strip_suffix(".git").is_none() {
            let dotted = format!("{}.git", plan.url.trim_end_matches('/'));
            if git.clone(&dotted)?.is_ok() {
                return Ok(Cloned::Folder(dest.to_owned()));
            }
        }
        return Ok(Cloned::Redirected);
    }
    let hint = clone_error_hint(&said, token.is_some(), !is_web(&plan.url));
    Ok(Cloned::Failed(match &plan.token.note {
        Some(note) => format!("{note} {hint}").trim().to_owned(),
        None => hint,
    }))
}
