// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the side process is started: the arguments and variables of `startUtil`, `ompConfigArgs` and
//! `applyAttributionEnv` in `desktop/acp_backend.ts`, in the same order.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_base::repo_root::{KEYSTONE, RepoResolution, gate_refusal};

use crate::acp::AcpSpawn;
use crate::omp_bin::{
    OMP_PROBE_TIMEOUT, OmpCandidateInput, OmpResolution, PathOmp, ProbeVerdict, resolve_omp_bin,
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
    /// Where the extensions are ([`lucid_base::repo_root::resolved_repo`]).
    pub repo: RepoResolution,
    /// The settings files, already written.
    pub overlays: ConfigOverlays,
    /// The working folder.
    pub workspace: String,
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
    /// Names, never values, of the variables whose values are hidden from tool results.
    pub redact_names: Vec<String>,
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
        }
    }
}

impl std::error::Error for LaunchError {}

impl Launch {
    /// The process to start.
    ///
    /// # Errors
    /// [`LaunchError`] when the gate, an extension or a settings file is not on disk. Only the
    /// preview extension, a tool this process never needs, may be absent.
    pub fn spawn(&self) -> Result<AcpSpawn, LaunchError> {
        let mut spawn = AcpSpawn::new(&*self.omp, self.args()?, &*self.workspace);
        let mut names = self.redact_names.clone();
        names.sort_unstable();
        names.dedup();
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
        Ok(spawn)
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

/// Which omp to start, proven by running `--version` (`ompBin`). `env_bin` is `LUCID_OMP_BIN`. Takes
/// up to 30 seconds per candidate on a slow machine, so ask once and keep the answer.
pub fn find_omp(env_bin: Option<&str>, home: &str) -> OmpResolution {
    let input = OmpCandidateInput {
        env_bin,
        installed: &[],
        home,
        exe_suffix: std::env::consts::EXE_SUFFIX,
        path_omp: PathOmp::Lookup,
    };
    resolve_omp_bin(&input, |candidate| {
        let mut command = Command::new(candidate);
        command.arg("--version");
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
        match Tool::start(&mut command, OMP_PROBE_TIMEOUT).map(Tool::finish) {
            Some(None) => ProbeVerdict::TimedOut,
            Some(Some(done)) if done.success => ProbeVerdict::Ran,
            None | Some(Some(_)) => ProbeVerdict::Failed,
        }
    })
}
