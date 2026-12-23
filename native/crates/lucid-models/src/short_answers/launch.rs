// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the side process is started: the arguments and variables of `startUtil`, `ompConfigArgs` and
//! `applyAttributionEnv` in `desktop/acp_backend.ts`, in the same order.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_base::repo_root::{KEYSTONE, RepoResolution, gate_refusal};

use super::program;
use super::start_folder::StartFolder;
use crate::acp::AcpSpawn;
use crate::omp_bin::{
    OMP_PROBE_TIMEOUT, OmpCandidateInput, OmpProof, OmpResolution, PathOmp, ProbeVerdict,
    resolve_omp_bin,
};
use crate::proc::Tool;

/// The `--config` files written for this start, in the order omp reads them (later wins).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new overlay must be a compile error at every start"
)]
pub struct ConfigOverlays {
    /// Who judges ([`lucid_policy::judgment_policy::write_judgment_overlay`]).
    pub judgment: PathBuf,
    /// The heavy roles ([`crate::model_roles::write_model_roles_overlay`]).
    pub model_roles: PathBuf,
    /// The tool-result window ([`crate::result_window::write_result_window_overlay`]).
    pub result_window: PathBuf,
    /// Whether a subagent call may pick its model.
    pub per_call_model: PathBuf,
    /// The skills of this workspace.
    pub skills: PathBuf,
}

/// How omp is told which folder it works in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new way must be handled")]
pub enum TellWorkspace {
    /// By `--cwd`, and by each session.
    ByFlag,
    /// By each session only: this version does not know `--cwd`.
    BySession,
}

/// The omp to start.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FoundOmp {
    /// Which one, and how sure that is.
    pub resolution: OmpResolution,
    /// For [`Launch::tell_workspace`].
    pub workspace: TellWorkspace,
}

/// The variables whose values are hidden from tool results.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum Redact {
    /// These names, never values, each as a shell variable is named. An empty list or any other
    /// text in it starts nothing: say [`Redact::Nothing`].
    Names(Vec<String>),
    /// The vault was read and hands no value to this process.
    Nothing {
        /// How that is known.
        reason: String,
    },
}

/// Everything one start needs. The host makes a new one for every start: settings, keys and the
/// lock may have changed since the last.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new input must be a compile error at every start"
)]
pub struct Launch {
    /// The omp program, by absolute path ([`find_omp`]).
    pub omp: String,
    /// The Bun that runs omp's script, by absolute path (`LUCID_BUN_BIN`). None is enough only for
    /// an omp that is a program itself.
    pub bun: Option<String>,
    /// A folder of LUCID's own, by absolute path. It is made when it is not there (its parent has to
    /// be), and nobody but the user may write to it. omp starts in a new folder in it that holds
    /// nothing but an empty `tsconfig.json`, on Windows also empty settings for Bun.
    pub own_folder: PathBuf,
    /// Where the extensions are ([`lucid_base::repo_root::resolved_repo`]).
    pub repo: RepoResolution,
    /// The settings files, already written.
    pub overlays: ConfigOverlays,
    /// The folder of the sessions, for `LUCID_REPO`. omp does not start in it.
    pub workspace: String,
    /// How omp learns the workspace ([`FoundOmp::workspace`]).
    pub tell_workspace: TellWorkspace,
    /// `LUCID_MODEL`: the last chat model, empty when unknown.
    pub model: String,
    /// `LUCID_IDENTITY`.
    pub identity: String,
    /// `LUCID_IDENTITY_SOURCE`.
    pub identity_source: String,
    /// The omp provider names of the Local Providers.
    pub judge_local_providers: Vec<String>,
    /// Judges that are not asked again.
    pub judge_bans: Vec<String>,
    /// What is hidden from tool results.
    pub redact: Redact,
    /// Windows: start without a console window.
    pub windows_hide: bool,
}

/// Why nothing was started.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaunchError {
    /// The security gate is not on disk, in the words every start uses.
    NoGate(String),
    /// This extension or settings file is not on disk.
    Missing(PathBuf),
    /// omp is nothing that can be started as it should be.
    Program(String),
    /// There is no folder to start in.
    StartFolder(String),
    /// The names to hide were none, or no names, or nothing to hide came without a reason.
    RedactNotStated,
    /// The question in which sandbox has no usable answer.
    NoSandbox(String),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoGate(refusal) => f.write_str(refusal),
            Self::Missing(path) => write!(
                f,
                "refusing to start the agent: {} is not on disk",
                path.display()
            ),
            Self::Program(problem) | Self::StartFolder(problem) => {
                write!(f, "refusing to start the agent: {problem}")
            }
            Self::RedactNotStated => f.write_str(
                "refusing to start the agent: it was not stated which variables to hide",
            ),
            Self::NoSandbox(problem) => {
                write!(
                    f,
                    "refusing to start the agent outside a sandbox: {problem}"
                )
            }
        }
    }
}

impl std::error::Error for LaunchError {}

/// A checked start, not yet in its sandbox.
#[derive(Debug)]
pub(super) struct Start {
    /// The process.
    pub(super) spawn: AcpSpawn,
    /// Its folder, there as long as this is.
    pub(super) folder: StartFolder,
}

impl Launch {
    /// The process to start, for the sandbox to wrap.
    ///
    /// Fails when the gate, an extension or a settings file is not on disk, when the variables to
    /// hide are not stated, or when omp or the folder to start in is not usable. Only the preview
    /// extension, a tool this process never needs, may be absent.
    pub(super) fn spawn(&self) -> Result<Start, LaunchError> {
        let own = self.args()?;
        let mut names = match &self.redact {
            Redact::Names(names) if !names.is_empty() && names.iter().all(|n| is_name(n)) => {
                names.clone()
            }
            Redact::Nothing { reason } if !reason.trim().is_empty() => Vec::new(),
            Redact::Names(_) | Redact::Nothing { .. } => return Err(LaunchError::RedactNotStated),
        };
        names.sort_unstable();
        names.dedup();
        let folder = StartFolder::new(&self.own_folder)?;
        let (cmd, mut args) = program::command(&self.omp, self.bun.as_deref(), &folder)?;
        args.extend(own);
        let mut spawn = AcpSpawn::new(cmd, args, folder.path());
        spawn.env = [
            ("LUCID_MODEL", self.model.clone()),
            ("LUCID_IDENTITY", self.identity.clone()),
            ("LUCID_IDENTITY_SOURCE", self.identity_source.clone()),
            ("LUCID_REPO", self.workspace.clone()),
            (
                "LUCID_JUDGE_LOCAL_PROVIDERS",
                self.judge_local_providers.join(","),
            ),
            ("LUCID_JUDGE_BANS", self.judge_bans.join(",")),
            ("LUCID_VAULT_REDACT_NAMES", names.join(",")),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into();
        spawn.windows_hide = self.windows_hide;
        Ok(Start { spawn, folder })
    }

    fn args(&self) -> Result<Vec<String>, LaunchError> {
        let root = Path::new(&self.repo.root);
        let gate: PathBuf = root.join(KEYSTONE.iter().collect::<PathBuf>());
        // `proven` was found out once per process; the file may be gone since.
        if !self.repo.proven || !gate.is_file() {
            return Err(LaunchError::NoGate(gate_refusal(&self.repo)));
        }
        let omp_dir = root.join("harness").join("omp");
        let mut args = vec!["acp".to_owned()];
        if self.tell_workspace == TellWorkspace::ByFlag {
            args.extend(["--cwd".to_owned(), self.workspace.clone()]);
        }
        let mut push = |flag: &str, path: &Path| {
            if !path.is_file() {
                return Err(LaunchError::Missing(path.to_owned()));
            }
            args.push(flag.to_owned());
            args.push(path.to_string_lossy().into_owned());
            Ok(())
        };
        push("-e", &gate)?;
        push("-e", &omp_dir.join("asksage_extension.ts"))?;
        push("-e", &omp_dir.join("azure_entra_extension.ts"))?;
        let preview = omp_dir.join("preview_extension.ts");
        if preview.is_file() {
            push("-e", &preview)?;
        }
        // The last extension, so it sees what the others leave of a tool result.
        push("-e", &omp_dir.join("vault_redact_extension.ts"))?;
        push("--config", &omp_dir.join("acp_config.yml"))?;
        push("--config", &self.overlays.judgment)?;
        push("--config", &self.overlays.model_roles)?;
        push("--config", &self.overlays.result_window)?;
        push("--config", &self.overlays.per_call_model)?;
        push("--config", &self.overlays.skills)?;
        Ok(args)
    }
}

/// The names `vault_redact_extension.ts` takes: `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Which omp to start, proven by running `--version` (`ompBin`), and whether its `--help` names
/// `--cwd`. `env_bin` is `LUCID_OMP_BIN`, `bun` and `own_folder` are those of [`Launch`]. Takes up
/// to 30 seconds per candidate on a slow machine, so ask once and keep the answer.
///
/// Asked before there is a [`Launch`]: in an empty folder, without a session.
///
/// # Errors
/// [`LaunchError::StartFolder`] when there is no folder to try them in.
pub fn find_omp(
    env_bin: Option<&str>,
    home: &str,
    bun: Option<&str>,
    own_folder: &Path,
) -> Result<FoundOmp, LaunchError> {
    let folder = StartFolder::new(own_folder)?;
    let input = OmpCandidateInput {
        env_bin,
        installed: &[],
        home,
        exe_suffix: std::env::consts::EXE_SUFFIX,
        path_omp: PathOmp::Lookup,
    };
    // None: it could not be started. Some(None): no answer in time.
    let ask = |omp: &str, question: &str| {
        let (cmd, args) = program::command(omp, bun, &folder).ok()?;
        let mut command = Command::new(cmd);
        command.args(args).arg(question).current_dir(folder.path());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
        Tool::start(&mut command, OMP_PROBE_TIMEOUT).map(Tool::finish)
    };
    let resolution = resolve_omp_bin(&input, |omp| match ask(omp, "--version") {
        Some(None) => ProbeVerdict::TimedOut,
        Some(Some(done)) if done.success => ProbeVerdict::Ran,
        None | Some(Some(_)) => ProbeVerdict::Failed,
    });
    let knows_flag = resolution.proof == OmpProof::Proven
        && ask(&resolution.bin, "--help")
            .flatten()
            .is_some_and(|help| {
                help.success && String::from_utf8_lossy(&help.stdout).contains("--cwd")
            });
    Ok(FoundOmp {
        resolution,
        workspace: if knows_flag {
            TellWorkspace::ByFlag
        } else {
            TellWorkspace::BySession
        },
    })
}
