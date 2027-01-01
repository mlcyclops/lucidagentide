// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one way the engine starts omp: short answers, the chat, and every later kind of session.
//!
//! `Launch::check` refuses what is not complete and names it, `Checked::contain` takes the answer to
//! "in which sandbox", and `Ready::connect` gives the `Omp` to talk to. There is no other way to an
//! `Omp`, and none of the steps starts with less than it was asked for.
//!
//! What every start has:
//!
//! - A new folder of LUCID's own to start in, with the two empty settings files Bun is told to
//!   use. omp goes to the workspace itself, by `--cwd`. LUCID's `start_preload.ts` keeps to that
//!   for whatever omp starts of itself.
//! - The environment the user started LUCID with, but for a few names, and LUCID's own variables
//!   (`Environment`), not the one of this process.
//! - LUCID's extensions and no others, through `native_session.ts`: one a session needs refuses
//!   the session by name when it is not on disk, does not load or does not finish. One it can do
//!   without is left out then, and `Omp::left_out` names it.
//! - LUCID's settings files, the last word among omp's settings.
//! - Nothing LUCID trusts, runs or cleans up lies in omp's own folder.

mod bash_rules;
pub use bash_rules::TheirRules;
mod environment;
mod folder;
mod models;
mod parts;
mod program;
mod sandbox;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};

use lucid_base::repo_root::{KEYSTONE, RepoResolution, gate_refusal};
use lucid_vault::env_name_policy::provider_key_envs;

use crate::acp::{AcpClient, AcpSpawn, Handlers};
use crate::omp_bin::{OmpCandidateInput, OmpResolution, PathOmp, ProbeVerdict, resolve_omp_bin};

pub use environment::Environment;
pub use models::{OMP_ROLES, Permitted};
pub use parts::LeftOut;
pub use program::{TESTED_BUN, TESTED_OMP};
pub use sandbox::{Carries, Isolation, Sandbox};

use folder::StartFolder;
use parts::Parts;
use program::Program;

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
    /// With [`Models::Managed`] the roles of [`Permitted`] win over it.
    pub model_roles: PathBuf,
    /// The tool-result window ([`crate::result_window::write_result_window_overlay`]).
    pub result_window: PathBuf,
    /// Whether a subagent call may pick its model.
    pub per_call_model: PathBuf,
    /// The skills of this workspace.
    pub skills: PathBuf,
}

/// The variables whose values are hidden from tool results.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum Redact {
    /// These names, never values, each as a shell variable is named. An empty list or any other
    /// text in it starts nothing: say [`Redact::Nothing`]. The provider keys and the secrets of
    /// the workspace that this start hands over are hidden too, and the user's own variables with
    /// a name shaped like a credential's.
    Names(Vec<String>),
    /// The vault was read and hands no value to this process. Refused next to one that does.
    Nothing {
        /// How that is known.
        reason: String,
    },
}

/// Who decides which models omp may send text to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a switch")]
pub enum Models {
    /// The organization's lists or the `AskSage` lock: these and no others.
    Managed(Permitted),
    /// The user.
    Free,
}

/// What the session is for.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new kind names its own parts")]
pub enum Session {
    /// The chat.
    Chat {
        /// LUCID's text after omp's system prompt.
        instructions: String,
        /// The user turned the code graph on.
        code_graph: bool,
        /// The secrets of this workspace, by the names they get.
        secrets: BTreeMap<String, String>,
    },
    /// A lane of the fleet: the chat's gates, without the tools that need the window or one owner.
    Lane {
        /// LUCID's text after omp's system prompt.
        instructions: String,
        /// The secrets of the lane's folder, by the names they get.
        secrets: BTreeMap<String, String>,
    },
    /// Text in, text out: no tool.
    ShortAnswer,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chat {
                code_graph,
                secrets,
                ..
            } => f
                .debug_struct("Chat")
                .field("code_graph", code_graph)
                .field("secrets", &secrets.keys())
                .finish_non_exhaustive(),
            Self::Lane { secrets, .. } => f
                .debug_struct("Lane")
                .field("secrets", &secrets.keys())
                .finish_non_exhaustive(),
            Self::ShortAnswer => f.write_str("ShortAnswer"),
        }
    }
}

/// A part of a session: the name of its file in `harness/omp`, and whether the session needs it.
type Part = (&'static str, bool);

/// The order matters: the gate is first, notes of the user come after the gates, and the redaction
/// is last, so that it sees what the others leave of a tool result.
const CHAT: [Part; 27] = [
    ("security_extension", true),
    ("mcp_result_gate", true),
    ("asksage_extension", false),
    ("azure_entra_extension", false),
    ("preview_extension", false),
    (CODE_GRAPH, false),
    ("knowledge_extension", false),
    ("artifact_tools_extension", false),
    ("agent_builder_extension", false),
    ("slash_command_extension", false),
    ("fleet_extension", false),
    ("sandbox_grant_extension", false),
    ("interject_extension", false),
    ("checkin_extension", true),
    ("commit_gate_extension", true),
    ("browser_extension", false),
    ("secret_intake_extension", false),
    ("design_extension", false),
    ("drift_extension", false),
    ("openfilm_extension", false),
    ("img2threejs_extension", false),
    ("tool_meta_extension", false),
    ("judgment_extension", false),
    ("stream_beat_extension", false),
    ("usage_capture_extension", false),
    ("open_work_extension", false),
    ("vault_redact_extension", true),
];
const CODE_GRAPH: &str = "codegraph_extension";
/// What a lane loads of [`CHAT`], in its order (`LANE_SESSION` of `harness/launcher/omp_start.ts`).
const LANE: [&str; 11] = [
    "security_extension",
    "mcp_result_gate",
    "asksage_extension",
    "azure_entra_extension",
    "artifact_tools_extension",
    "interject_extension",
    "checkin_extension",
    "commit_gate_extension",
    "stream_beat_extension",
    "usage_capture_extension",
    "vault_redact_extension",
];
/// LUCID's settings files that are the same for every session, in the order of `ompConfigs()`.
const STATIC: [&str; 3] = ["acp_config.yml", "cache_config.yml", "browser_approval.yml"];
const SHORT_ANSWER: [Part; 5] = [
    ("security_extension", true),
    ("refuse_tools_extension", true),
    ("asksage_extension", true),
    ("azure_entra_extension", true),
    ("vault_redact_extension", true),
];

/// What this installation starts omp with, whatever the session is for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new input must be a compile error at every start"
)]
pub struct Base {
    /// The Bun that runs omp's script, by absolute path (`LUCID_BUN_BIN`).
    pub bun: String,
    /// A folder of LUCID's own, by absolute path, not in omp's. It is made when it is not there
    /// (its parent has to be), and nobody but the user may write to it. omp starts in a new folder
    /// in it.
    pub own_folder: PathBuf,
    /// Where LUCID's files are ([`lucid_base::repo_root::resolved_repo`]).
    pub repo: RepoResolution,
    /// The variables omp gets.
    pub environment: Environment,
}

/// Everything one start needs. The host makes a new one for every start: settings, keys and the
/// lock may have changed since the last.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new input must be a compile error at every start"
)]
pub struct Launch {
    /// This installation.
    pub base: Base,
    /// omp's script or the shim beside it, by absolute path ([`find_omp`]).
    pub omp: String,
    /// What the session is for.
    pub session: Session,
    /// Who decides about models.
    pub models: Models,
    /// The settings files, already written, not in omp's folder.
    pub overlays: ConfigOverlays,
    /// The folder of the sessions, by absolute path. omp goes there by itself and does not start
    /// in it.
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
    /// What is hidden from tool results.
    pub redact: Redact,
    /// Windows: start without a console window.
    pub windows_hide: bool,
    /// Cents this omp and its sub-agents may spend (`--max-cost`): omp sends no model request once
    /// they are spent. The argument comes last and stands above every settings file. None: no cap.
    pub max_cost_cents: Option<NonZeroU32>,
}

/// Why nothing was started.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaunchError {
    /// The security gate is not on disk, in the words every start uses.
    NoGate(String),
    /// This file of LUCID's is not on disk, or cannot be used.
    Missing(PathBuf),
    /// This file or folder lies in omp's own folder.
    InOmpFolder(PathBuf),
    /// omp is nothing that can be started as it should be.
    Program(String),
    /// There is no folder to start in.
    StartFolder(String),
    /// The workspace is not named by an absolute path.
    Workspace(String),
    /// A variable that may not be handed over, or one that is needed and not known.
    Environment(String),
    /// The names to hide were none, or no names, or nothing to hide came without a reason or next
    /// to a secret.
    RedactNotStated,
    /// The own folder lies in the workspace.
    InWorkspace(PathBuf),
    /// The permitted models say nothing, or a role has another one.
    Models(String),
    /// The user's and the project's rules for shell commands could not be read.
    Rules(String),
    /// The question in which sandbox has no usable answer.
    NoSandbox(String),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const REFUSED: &str = "refusing to start the agent";
        match self {
            Self::NoGate(refusal) => f.write_str(refusal),
            Self::Missing(path) => write!(f, "{REFUSED}: {} is not on disk", path.display()),
            Self::InOmpFolder(path) => write!(
                f,
                "{REFUSED}: {} is in omp's own folder, where LUCID keeps nothing it relies on",
                path.display()
            ),
            Self::Program(problem)
            | Self::StartFolder(problem)
            | Self::Environment(problem)
            | Self::Models(problem)
            | Self::Rules(problem) => write!(f, "{REFUSED}: {problem}"),
            Self::InWorkspace(path) => write!(
                f,
                "{REFUSED}: {} is in the workspace, where LUCID keeps nothing it relies on",
                path.display()
            ),
            Self::Workspace(path) => {
                write!(
                    f,
                    "{REFUSED}: the workspace {path:?} is not an absolute path"
                )
            }
            Self::RedactNotStated => {
                write!(f, "{REFUSED}: it was not stated which variables to hide")
            }
            Self::NoSandbox(problem) => write!(f, "{REFUSED} outside a sandbox: {problem}"),
        }
    }
}

impl std::error::Error for LaunchError {}

/// A complete start that has no sandbox yet.
#[derive(Debug)]
pub struct Checked {
    spawn: AcpSpawn,
    folder: StartFolder,
    theirs: TheirRules,
}

impl Checked {
    /// The user's and the project's rules, which this start sets aside.
    pub fn their_rules(&self) -> &TheirRules {
        &self.theirs
    }
    /// What would run, for the sandbox to wrap. Its folder is there as long as `self` is, and
    /// needs no more than reading.
    pub fn spawn(&self) -> &AcpSpawn {
        &self.spawn
    }

    /// Put it in the sandbox of `answer`.
    ///
    /// # Errors
    /// [`LaunchError::NoSandbox`] when the answer is no usable one.
    pub fn contain(self, answer: Sandbox) -> Result<Ready, LaunchError> {
        let (spawn, release) = sandbox::contain(self.spawn, answer)?;
        Ok(Ready {
            spawn,
            folder: self.folder,
            release,
        })
    }
}

/// A start that may run.
pub struct Ready {
    spawn: AcpSpawn,
    folder: StartFolder,
    release: sandbox::Release,
}

impl fmt::Debug for Ready {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ready")
            .field("spawn", &self.spawn)
            .finish_non_exhaustive()
    }
}

impl Ready {
    /// The client of this start. Nothing runs before its [`AcpClient::start`]. `log` takes omp's
    /// stderr ([`crate::acp::acp_log_path`]).
    pub fn connect(self, mut handlers: Handlers, log: Option<PathBuf>) -> Omp {
        let parts = Parts::default();
        handlers.on_stderr = parts.listen(handlers.on_stderr);
        let client = AcpClient::new(self.spawn, handlers, log);
        client.release_after_start(self.release);
        Omp {
            client,
            parts,
            folder: Arc::new(Mutex::new(Some(self.folder))),
        }
    }
}

impl Ready {
    /// Replace the variables omp is to get with what `change` makes of them.
    pub fn map_env(&mut self, change: impl FnOnce(&[(String, String)]) -> Vec<(String, String)>) {
        self.spawn.env = change(&self.spawn.env);
    }

    /// As [`connect`](Self::connect), for an omp that a lane holder owns and keeps running after
    /// this process ([`AcpClient::start_held`]). The folder it starts in then stays, also over
    /// later starts, until [`remove_held_folder`] is called with the path given here, once that omp
    /// has ended.
    ///
    /// # Errors
    /// [`LaunchError::StartFolder`] when the folder could not be marked as held; nothing starts.
    pub fn connect_held(
        mut self,
        handlers: Handlers,
        log: Option<PathBuf>,
    ) -> Result<(Omp, PathBuf), LaunchError> {
        if let Err(error) = self.folder.hold() {
            // Nothing starts, so nothing else will.
            if let Some(release) = self.release.take() {
                release();
            }
            return Err(error);
        }
        let folder = self.folder.path().to_owned();
        Ok((self.connect(handlers, log), folder))
    }
}

/// Remove the folder a held omp was started in ([`Ready::connect_held`]), once it has ended.
/// Anything else stays as it is.
pub fn remove_held_folder(folder: &Path) {
    folder::remove_held(folder);
}

/// An omp that was started here, or is about to be. Clones share it. Its folder goes with
/// [`stop`](Self::stop), else with the last of them.
#[derive(Debug, Clone)]
pub struct Omp {
    client: AcpClient,
    parts: Parts,
    folder: Arc<Mutex<Option<StartFolder>>>,
}

impl Omp {
    /// The connection.
    pub fn client(&self) -> &AcpClient {
        &self.client
    }

    /// End the process; true once that is confirmed, and then its folder is gone, whoever else
    /// still has this.
    pub fn stop(&self) -> bool {
        if !self.client.stop() {
            return false;
        }
        // Removed under the lock: a second caller returns only after it is gone.
        let mut folder = self.folder.lock().unwrap_or_else(PoisonError::into_inner);
        drop(folder.take());
        true
    }

    /// The parts this session has to do without, with the reason. None: omp has not said so far,
    /// which it does while it opens the session.
    pub fn left_out(&self, session: &str) -> Option<Vec<LeftOut>> {
        self.parts.left_out(session)
    }

    /// The names in the user's own `.env` files that omp does not get and that have no other value,
    /// by file, for the host to tell the user once. omp has said so when it answers `initialize`.
    pub fn names_left_out(&self) -> BTreeMap<String, BTreeSet<String>> {
        self.parts.names_left_out()
    }
}

impl Base {
    /// `harness/omp`, once the gate is there.
    fn parts(&self) -> Result<PathBuf, LaunchError> {
        let root = Path::new(&self.repo.root);
        let gate: PathBuf = root.join(KEYSTONE.iter().collect::<PathBuf>());
        // `proven` was found out once per process; the file may be gone since.
        if !self.repo.proven || !gate.is_file() {
            return Err(LaunchError::NoGate(gate_refusal(&self.repo)));
        }
        Ok(root.join("harness").join("omp"))
    }

    /// What to run for `omp`, once all of it is there.
    fn program(&self, omp: &str) -> Result<Program<'_>, LaunchError> {
        let parts = self.parts()?;
        self.outside_omp([Path::new(&self.bun), Path::new(omp), &parts])?;
        Program::find(omp, &self.bun, &parts, &self.environment)
    }

    fn folder(&self) -> Result<StartFolder, LaunchError> {
        self.outside_omp([self.own_folder.as_path()])?;
        StartFolder::new(&self.own_folder)
    }

    fn outside_omp<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a Path>,
    ) -> Result<(), LaunchError> {
        let omp = self.environment.omp_folders()?;
        paths
            .into_iter()
            .find(|path| omp.holds(path))
            .map_or(Ok(()), |path| Err(LaunchError::InOmpFolder(path.into())))
    }
}

impl Launch {
    /// Everything about this start but its sandbox.
    ///
    /// # Errors
    /// A file, a name or an answer that is missing or cannot be used, by its name.
    pub fn check(&self) -> Result<Checked, LaunchError> {
        let parts = self.base.parts()?;
        if !Path::new(&self.workspace).is_absolute() {
            return Err(LaunchError::Workspace(self.workspace.clone()));
        }
        let workspace = environment::resolved(Path::new(&self.workspace));
        if environment::within(&workspace, &environment::resolved(&self.base.own_folder)) {
            return Err(LaunchError::InWorkspace(self.base.own_folder.clone()));
        }
        let extensions = self.extensions(&parts)?;
        let settings = self.settings(&parts)?;
        let environment = self.environment()?;
        let program = self.base.program(&self.omp)?;
        let folder = self.base.folder()?;
        let (cmd, mut args) = program.command(&folder);
        args.extend(["acp".into(), "--cwd".into(), self.workspace.clone()]);
        args.extend(extensions);
        let mut config = |path: &Path| {
            args.extend(["--config".into(), path.to_string_lossy().into_owned()]);
        };
        // The answer to the user's own allow rules is over their files, and under LUCID's.
        let mut theirs = TheirRules::default();
        if self.session != Session::ShortAnswer {
            let rules;
            (theirs, rules) = bash_rules::of(&self.base, Path::new(&self.workspace), &folder)?;
            config(&folder.write_rules(&rules)?);
        }
        for path in &settings {
            config(path);
        }
        if let Models::Managed(permitted) = &self.models {
            config(&folder.write_roles(&permitted.roles(&self.model)?)?);
        }
        config(&on_disk(parts.join("native_session.yml"))?);
        match &self.session {
            // One argument each: no text becomes an option of its own.
            Session::Chat { instructions, .. } | Session::Lane { instructions, .. } => {
                // omp's own default runs every tool unasked (`ASK_ALL_ARGS` of `desktop/tool_approval.ts`).
                args.extend(["--approval-mode".into(), "always-ask".into()]);
                args.push(format!("--append-system-prompt={instructions}"));
            }
            Session::ShortAnswer => args.push("--tools=".into()),
        }
        if let Some(cents) = self.max_cost_cents {
            args.push(format!(
                "--max-cost={}.{:02}",
                cents.get() / 100,
                cents.get() % 100
            ));
        }
        let mut spawn = AcpSpawn::new(cmd, args, folder.path());
        spawn.env = environment;
        spawn.inherit_env = false;
        spawn.windows_hide = self.windows_hide;
        Ok(Checked {
            spawn,
            folder,
            theirs,
        })
    }

    /// The one extension omp gets, and the parts it loads.
    fn extensions(&self, parts: &Path) -> Result<[String; 3], LaunchError> {
        let (all, code_graph) = match &self.session {
            Session::Chat { code_graph, .. } => (&CHAT[..], *code_graph),
            Session::Lane { .. } => (&CHAT[..], false),
            Session::ShortAnswer => (&SHORT_ANSWER[..], false),
        };
        let lane = matches!(self.session, Session::Lane { .. });
        let mut names = Vec::new();
        for &(name, needed) in all.iter().filter(|part| !lane || LANE.contains(&part.0)) {
            let there = on_disk(parts.join(format!("{name}.ts")));
            if needed {
                there?;
                names.push(format!("{name}!"));
            } else if there.is_ok() && (name != CODE_GRAPH || code_graph) {
                names.push(name.to_owned());
            }
        }
        let loader = on_disk(parts.join("native_session.ts"))?;
        Ok([
            "--trusted-extension".into(),
            loader.to_string_lossy().into_owned(),
            format!("--lucid-parts={}", names.join(",")),
        ])
    }

    /// The settings files before those written for this start.
    fn settings(&self, parts: &Path) -> Result<Vec<PathBuf>, LaunchError> {
        let o = &self.overlays;
        let written = [
            &o.judgment,
            &o.model_roles,
            &o.result_window,
            &o.per_call_model,
            &o.skills,
        ];
        self.base.outside_omp(written.map(PathBuf::as_path))?;
        let mut files = STATIC.map(|name| parts.join(name)).to_vec();
        files.extend(written.map(Clone::clone));
        // omp asks by its mode only where LUCID decides about the calls of sub-agents (`desktopConfigs()`).
        let decides = self.base.environment.lucid.get("LUCID_TOOL_APPROVAL_URL");
        if decides.is_some_and(|url| !url.is_empty()) {
            files.push(parts.join("acp_desktop.yml"));
        }
        if let Models::Managed(_) = self.models {
            files.push(parts.join("native_managed_models.yml"));
        }
        if self.session == Session::ShortAnswer {
            files.push(parts.join("native_short_answer.yml"));
        }
        files.into_iter().map(on_disk).collect()
    }

    fn environment(&self) -> Result<Vec<(String, String)>, LaunchError> {
        let nothing = BTreeMap::new();
        let secrets = match &self.session {
            Session::Chat { secrets, .. } | Session::Lane { secrets, .. } => secrets,
            Session::ShortAnswer => &nothing,
        };
        let permitted = match &self.models {
            Models::Managed(permitted) => Some(permitted.to_text()?),
            Models::Free => None,
        };
        let user = &self.base.environment;
        let mut env = user.build(
            &self.base.repo.root,
            Path::new(&self.workspace),
            secrets,
            &self.models,
        )?;
        let credentials = user.credentials(&env)?;
        let keys = provider_key_envs();
        let handed = secrets.keys().map(String::as_str);
        let vault = self.base.environment.keys.keys().map(String::as_str);
        let mut hidden: BTreeSet<&str> = handed
            .chain(vault.filter(|name| keys.contains(name)))
            .collect();
        match &self.redact {
            Redact::Names(names) if !names.is_empty() && names.iter().all(|n| is_name(n)) => {
                hidden.extend(names.iter().map(String::as_str));
            }
            Redact::Nothing { reason } if !reason.trim().is_empty() && hidden.is_empty() => {}
            Redact::Names(_) | Redact::Nothing { .. } => return Err(LaunchError::RedactNotStated),
        }
        hidden.extend(credentials.iter().map(String::as_str));
        let hidden: Vec<&str> = hidden.into_iter().collect();
        for (name, value) in [
            ("LUCID_MODEL", self.model.clone()),
            ("LUCID_IDENTITY", self.identity.clone()),
            ("LUCID_IDENTITY_SOURCE", self.identity_source.clone()),
            ("LUCID_REPO", self.workspace.clone()),
            (
                "LUCID_JUDGE_LOCAL_PROVIDERS",
                self.judge_local_providers.join(","),
            ),
            ("LUCID_JUDGE_BANS", self.judge_bans.join(",")),
            ("LUCID_VAULT_REDACT_NAMES", hidden.join(",")),
        ] {
            environment::put(&mut env, name, value);
        }
        if let Some(permitted) = permitted {
            environment::put(&mut env, environment::PERMITTED_MODELS, permitted);
        }
        Ok(env.into_iter().collect())
    }
}

fn on_disk(path: PathBuf) -> Result<PathBuf, LaunchError> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(LaunchError::Missing(path))
    }
}

/// The names `vault_redact_extension.ts` takes: `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The omp to start.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FoundOmp {
    /// Which one, and how sure that is.
    pub resolution: OmpResolution,
    /// Why candidates that are there were not even tried, in order.
    pub refused: Vec<String>,
}

/// Which omp to start: the first that is there, is one LUCID was tested with, and has everything a
/// start needs. None is run for it; a start that fails says so itself. `env_bin` is
/// `LUCID_OMP_BIN`.
///
/// # Errors
/// What is missing for any start: a file of LUCID's, or the user's home folder.
pub fn find_omp(env_bin: Option<&str>, base: &Base) -> Result<FoundOmp, LaunchError> {
    base.parts()?;
    let home = base.environment.home()?.to_string_lossy().into_owned();
    let input = OmpCandidateInput {
        env_bin,
        installed: &[],
        home: &home,
        exe_suffix: std::env::consts::EXE_SUFFIX,
        path_omp: PathOmp::Lookup,
    };
    let mut refused = Vec::new();
    let resolution = resolve_omp_bin(&input, |omp| match base.program(omp) {
        Ok(_) => ProbeVerdict::Ran,
        Err(why) => {
            if Path::new(omp).exists() {
                refused.push(why.to_string());
            }
            ProbeVerdict::Failed
        }
    });
    Ok(FoundOmp {
        resolution,
        refused,
    })
}

/// In this folder, with these variables only, without a window.
fn quiet<'a>(
    command: &mut Command,
    folder: &Path,
    env: impl IntoIterator<Item = (&'a String, &'a String)>,
) {
    command.current_dir(folder).env_clear().envs(env);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000); // CREATE_NO_WINDOW
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread that ends a timed-out process can still have it when the engine is dropped.
    #[test]
    fn the_start_folder_goes_when_the_process_ends_not_with_the_last_holder() {
        let base = std::env::temp_dir().join(format!("lucid-omp-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("base");
        let folder = StartFolder::new(&base.join("own")).expect("made");
        let path = folder.path().to_owned();
        let ready = Ready {
            spawn: AcpSpawn::new("never-started", Vec::new(), path.clone()),
            folder,
            release: None,
        };
        let omp = ready.connect(Handlers::default(), None);
        let other = omp.clone();
        assert!(omp.stop());
        assert!(!path.exists(), "{path:?}");
        drop(other);
        std::fs::remove_dir_all(&base).expect("clean up");
    }
}
