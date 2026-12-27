// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/sandbox_control.ts`: On/Off control policy for the Windows `AppContainer` sandbox (pure).

use crate::jsutil::js_trim;

/// The `sandbox.windows.mode` setting.
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxWindowsMode {
    /// Sandbox on (the default).
    Auto,
    /// User turned the sandbox off.
    Off,
}

impl SandboxWindowsMode {
    /// The setting's string form.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }
}

impl std::str::FromStr for SandboxWindowsMode {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "auto" => Ok(Self::Auto),
            "off" => Ok(Self::Off),
            _ => Err(()),
        }
    }
}

/// MXC sandbox backend status as reported by the host.
#[derive(Debug, Clone, PartialEq)]
pub struct MxcView {
    /// MXC runtime is staged on this host.
    pub staged: bool,
    /// Isolation tier, if known.
    pub tier: Option<String>,
    /// Host preparation steps still needed.
    pub prep_needed: Vec<String>,
    /// Loopback exemption still needed.
    pub loopback_needed: bool,
    /// Where the status came from.
    pub source: Option<String>,
    /// Why MXC is or is not usable.
    pub reason: Option<String>,
    /// Boot task installed, if known.
    pub boot_task: Option<bool>,
}

/// What the sandbox On/Off control shows.
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the TS view object field for field"
)]
#[derive(Debug, Clone, PartialEq)]
pub struct SandboxControlView {
    /// The sandbox can run on this host.
    pub available: bool,
    /// The user turned it off (and policy allows that).
    pub user_off: bool,
    /// Organization policy requires isolation.
    pub policy_locked: bool,
    /// The `AppContainer` profile is registered.
    pub registered: bool,
    /// Organization policy manages the folder list.
    pub folders_locked: bool,
    /// MXC backend status.
    pub mxc: Option<MxcView>,
}

/// Inputs to [`sandbox_control_view`].
#[derive(Debug, Clone)]
pub struct SandboxControlInput {
    /// `process.platform` value.
    pub platform: String,
    /// The sandbox helper ships with this build.
    pub helper_bundled: bool,
    /// The user's mode setting.
    pub mode: Option<SandboxWindowsMode>,
    /// Organization policy requires isolation.
    pub policy_requires_isolation: bool,
    /// The `AppContainer` profile is registered.
    pub registered: bool,
    /// Organization policy manages the folder list.
    pub folders_locked: Option<bool>,
    /// MXC backend status.
    pub mxc: Option<MxcView>,
}

/// Builds the On/Off control view.
#[must_use]
pub fn sandbox_control_view(i: SandboxControlInput) -> SandboxControlView {
    let available =
        i.platform == "win32" && (i.helper_bundled || i.mxc.as_ref().is_some_and(|m| m.staged));
    SandboxControlView {
        available,
        user_off: available
            && i.mode == Some(SandboxWindowsMode::Off)
            && !i.policy_requires_isolation,
        policy_locked: i.policy_requires_isolation,
        registered: available && i.registered,
        folders_locked: i.folders_locked.unwrap_or(false),
        mxc: i.mxc,
    }
}

/// Which MXC host preparation steps to run.
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the TS steps object field for field"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MxcHostPrepSteps {
    /// Prepare the system drive.
    pub system_drive: bool,
    /// Prepare the null device.
    pub null_device: bool,
    /// Add the loopback exemption.
    pub loopback: bool,
    /// Install the boot task.
    pub boot_task: bool,
}

/// Host prep steps still needed for a staged MXC, or `None` when nothing is needed.
#[must_use]
pub fn mxc_host_prep_steps(v: &SandboxControlView) -> Option<MxcHostPrepSteps> {
    let m = v.mxc.as_ref().filter(|m| m.staged)?;
    let null_device = m.prep_needed.iter().any(|s| s == "prepare-null-device");
    let steps = MxcHostPrepSteps {
        system_drive: m.prep_needed.iter().any(|s| s == "prepare-system-drive"),
        null_device,
        loopback: m.loopback_needed,
        boot_task: null_device,
    };
    (steps.system_drive || steps.null_device || steps.loopback).then_some(steps)
}

/// True when the user turned the sandbox off and policy does not forbid it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors the TS function"
)]
#[must_use]
pub fn user_turned_sandbox_off(
    mode: Option<SandboxWindowsMode>,
    policy_requires_isolation: bool,
) -> bool {
    mode == Some(SandboxWindowsMode::Off) && !policy_requires_isolation
}

/// A requested mode change.
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeRequest {
    /// Turn the sandbox off.
    Off,
    /// Turn the sandbox on.
    Auto,
    /// Remove the Windows registration.
    Unregister,
}

/// What to do for a [`ModeRequest`].
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
#[derive(Debug, Clone, PartialEq)]
pub enum ModeAction {
    /// Set the mode to off.
    SetOff,
    /// Set the mode to on.
    SetOn {
        /// Register the profile before turning on.
        register_first: bool,
    },
    /// Remove the Windows registration.
    Unregister,
    /// Refuse the request.
    Refuse {
        /// User-facing reason.
        reason: String,
    },
}

fn refuse(s: &str) -> ModeAction {
    ModeAction::Refuse {
        reason: s.to_string(),
    }
}

/// Plans the action for a mode change request.
#[must_use]
pub fn plan_mode_change(req: ModeRequest, v: &SandboxControlView) -> ModeAction {
    if !v.available {
        return refuse("the Windows sandbox helper is not available on this host");
    }
    match req {
        ModeRequest::Off => {
            if v.policy_locked {
                return refuse(
                    "your organization's policy requires the sandbox; it cannot be turned off here",
                );
            }
            ModeAction::SetOff
        }
        ModeRequest::Unregister => {
            if v.policy_locked {
                return refuse(
                    "your organization's policy requires the sandbox; its Windows registration stays",
                );
            }
            if !v.user_off {
                return refuse("turn the sandbox off first, then remove its Windows registration");
            }
            ModeAction::Unregister
        }
        ModeRequest::Auto => ModeAction::SetOn {
            register_first: !v.registered,
        },
    }
}

fn bs_trim(path: &str) -> String {
    path.replace('/', "\\").trim_end_matches('\\').to_string()
}

/// Reason a folder cannot be granted to the sandbox, or `None` when it can.
#[must_use]
pub fn refuse_grant_path(path: &str, home: &str, data_root: Option<&str>) -> Option<String> {
    let n = bs_trim(path);
    let lower = n.to_lowercase();
    // /^[a-z]:\\/i.test(n + "\\")
    let nb = format!("{n}\\");
    let b = nb.as_bytes();
    if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\') {
        return Some("pick a folder on a local drive (a network path cannot be granted)".into());
    }
    if n.len() == 2 && n.as_bytes()[0].is_ascii_alphabetic() && n.as_bytes()[1] == b':' {
        return Some("a whole drive is too broad - pick a folder inside it".into());
    }
    let h = bs_trim(home).to_lowercase();
    if lower == h {
        return Some("your whole user folder is too broad - pick a folder inside it".into());
    }
    if h.starts_with(&format!("{lower}\\")) {
        return Some("this folder holds your whole user folder, which is too broad - pick a folder inside your user folder".into());
    }
    if let Some(rest) = windows_rest(&lower)
        && (dir_or_end(rest, "windows")
            || dir_or_end(rest, "program files")
            || dir_or_end(rest, "program files (x86)"))
    {
        return Some("Windows and Program Files are already readable by the sandbox and cannot be changed here".into());
    }
    match data_root_relation(&n, data_root) {
        Some(Relation::Holds) => Some("this folder holds LUCID's own data folder (saved folder grants, reports), which the sandbox is never given; pick a folder that does not contain it".into()),
        Some(Relation::Inside) => Some("this folder is inside LUCID's own data folder (saved folder grants, reports), which the sandbox is never given; pick a folder outside it".into()),
        None => None,
    }
}

/// After a `x:\` prefix (x an ASCII letter).
fn windows_rest(lower: &str) -> Option<&str> {
    let b = lower.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        .then(|| &lower[3..])
}

fn dir_or_end(rest: &str, name: &str) -> bool {
    rest.strip_prefix(name)
        .is_some_and(|r| r.is_empty() || r.starts_with('\\'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relation {
    Holds,
    Inside,
}

fn data_root_relation(path: &str, data_root: Option<&str>) -> Option<Relation> {
    let dr = data_root.filter(|d| !d.is_empty())?;
    let n = bs_trim(path).to_lowercase();
    let r = bs_trim(dr).to_lowercase();
    if n == r || r.starts_with(&format!("{n}\\")) {
        return Some(Relation::Holds);
    }
    n.starts_with(&format!("{r}\\")).then_some(Relation::Inside)
}

/// Reason the sandbox cannot start because it would reach LUCID's data folder.
#[expect(
    clippy::similar_names,
    reason = "names mirror the TS rw/rx grant lists"
)]
#[must_use]
pub fn data_root_refusal(
    workspace: &str,
    grant_rw: &[String],
    grant_rx: &[String],
    data_root: Option<&str>,
) -> Option<String> {
    if let Some(ws) = data_root_relation(workspace, data_root) {
        return Some(format!(
            "the workspace {workspace} {} LUCID's own data folder ({}), which the sandbox is never given. Open a different folder as the workspace.",
            if ws == Relation::Holds {
                "holds"
            } else {
                "is inside"
            },
            data_root.unwrap_or("")
        ));
    }
    let held = grant_rw
        .iter()
        .chain(grant_rx)
        .find(|p| data_root_relation(p, data_root) == Some(Relation::Holds))?;
    Some(format!(
        "the sandbox would be given {held}, which holds LUCID's own data folder ({}). Remove it from the sandbox's folders to start.",
        data_root.unwrap_or("")
    ))
}

/// Reason the user cannot add a folder, or `None` when they can.
#[must_use]
pub fn refuse_user_folder_add(v: &SandboxControlView) -> Option<String> {
    if !v.available {
        return Some("the Windows sandbox helper is not available on this host".into());
    }
    if v.folders_locked {
        return Some("your organization manages which folders the sandbox can reach; ask your administrator to add one".into());
    }
    None
}

/// Expands `%VAR%` and a leading `~` in a policy folder entry; `None` when a variable is unset.
#[must_use]
pub fn expand_policy_path(
    raw: &str,
    env: &[(String, Option<String>)],
    home: &str,
) -> Option<String> {
    let mut lookup: Vec<(String, &Option<String>)> = Vec::new();
    for (k, v) in env {
        let k = k.to_lowercase();
        match lookup.iter_mut().find(|(kk, _)| *kk == k) {
            Some(e) => e.1 = v,
            None => lookup.push((k, v)),
        }
    }
    let t = js_trim(raw);
    let mut out = String::new();
    let mut missing = false;
    let mut rest = t;
    while let Some(i) = rest.find('%') {
        let after = &rest[i + 1..];
        match after.find('%') {
            None => break,
            Some(0) => {
                out.push_str(&rest[..=i]);
                rest = after;
            }
            Some(j) => {
                out.push_str(&rest[..i]);
                let name = after[..j].to_lowercase();
                match lookup
                    .iter()
                    .find(|(k, _)| *k == name)
                    .and_then(|(_, v)| v.as_deref())
                    .filter(|v| !v.is_empty())
                {
                    Some(v) => out.push_str(v),
                    None => missing = true,
                }
                rest = &after[j + 1..];
            }
        }
    }
    out.push_str(rest);
    if missing || out.is_empty() {
        return None;
    }
    if out == "~" || out.starts_with("~\\") || out.starts_with("~/") {
        out = format!("{home}{}", &out[1..]);
    }
    Some(bs_trim(&out))
}

/// A policy folder entry that was not granted.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedEntry {
    /// The raw policy entry.
    pub entry: String,
    /// Why it was skipped.
    pub why: String,
}

/// Folders policy grants to the sandbox.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PolicyFolderPlan {
    /// Read-only folders.
    pub grant_rx: Vec<String>,
    /// Read-write folders.
    pub grant_rw: Vec<String>,
    /// Entries not granted.
    pub skipped: Vec<SkippedEntry>,
}

/// Inputs to [`policy_folder_plan`].
pub struct PolicyFolderPlanInput<'a> {
    /// Read-only policy entries.
    pub read: Vec<String>,
    /// Read-write policy entries.
    pub read_write: Vec<String>,
    /// Environment variables for `%VAR%` expansion.
    pub env: Vec<(String, Option<String>)>,
    /// User home folder.
    pub home: String,
    /// LUCID's data folder.
    pub data_root: Option<String>,
    /// Folder existence check.
    pub is_dir: &'a dyn Fn(&str) -> bool,
}

impl std::fmt::Debug for PolicyFolderPlanInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PolicyFolderPlanInput")
            .field("read", &self.read)
            .field("read_write", &self.read_write)
            .field("env", &self.env)
            .field("home", &self.home)
            .field("data_root", &self.data_root)
            .finish_non_exhaustive()
    }
}

/// Resolves policy folder entries into grants and skips.
#[expect(
    clippy::needless_pass_by_value,
    reason = "public signature mirrors the TS function; callers pass the input by value"
)]
#[must_use]
pub fn policy_folder_plan(i: PolicyFolderPlanInput<'_>) -> PolicyFolderPlan {
    let mut plan = PolicyFolderPlan::default();
    let mut seen: Vec<String> = Vec::new();
    let mut take = |entry: &str, rw: bool, plan: &mut PolicyFolderPlan| {
        let skip = |plan: &mut PolicyFolderPlan, why: &str| {
            plan.skipped.push(SkippedEntry {
                entry: entry.to_string(),
                why: why.to_string(),
            });
        };
        let path = match expand_policy_path(entry, &i.env, &i.home) {
            Some(p) if !p.is_empty() => p,
            _ => {
                skip(plan, "an environment variable in it is not set");
                return;
            }
        };
        if let Some(refused) = refuse_grant_path(&path, &i.home, i.data_root.as_deref()) {
            skip(plan, &refused);
            return;
        }
        let key = path.to_lowercase();
        if seen.contains(&key) {
            return;
        }
        if !(i.is_dir)(&path) {
            skip(plan, "no such folder on this machine");
            return;
        }
        seen.push(key);
        if rw {
            plan.grant_rw.push(path);
        } else {
            plan.grant_rx.push(path);
        }
    };
    for e in &i.read_write {
        take(e, true, &mut plan);
    }
    for e in &i.read {
        take(e, false, &mut plan);
    }
    plan
}

/// Sandbox access mode for a folder.
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderMode {
    /// Read and execute.
    Rx,
    /// Read and write.
    Rw,
}

impl FolderMode {
    /// The mode's string form.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rx => "rx",
            Self::Rw => "rw",
        }
    }
}

/// One folder the sandbox can reach, with why.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeFolderView {
    /// Folder path.
    pub path: String,
    /// Access mode.
    pub mode: FolderMode,
    /// Why the sandbox has it.
    pub why: String,
}

/// Inputs to [`runtime_folder_view`].
#[derive(Debug, Clone)]
pub struct RuntimeFolderViewInput {
    /// Current workspace.
    pub workspace: String,
    /// Runtime read-only grants.
    pub grant_rx: Vec<String>,
    /// Agent state read-write grants.
    pub grant_rw: Vec<String>,
    /// Temp folder, hidden from the list.
    pub tmp_dir: String,
    /// Policy grants.
    pub policy: Option<PolicyFolderPlan>,
}

/// Lists the folders the sandbox can reach at runtime.
#[expect(
    clippy::needless_pass_by_value,
    reason = "public signature mirrors the TS function; callers pass the input by value"
)]
#[must_use]
pub fn runtime_folder_view(i: RuntimeFolderViewInput) -> Vec<RuntimeFolderView> {
    let f = |p: &str, mode, why: &str| RuntimeFolderView {
        path: p.to_string(),
        mode,
        why: why.to_string(),
    };
    let mut out = vec![f(&i.workspace, FolderMode::Rw, "the current workspace")];
    if let Some(p) = &i.policy {
        for x in &p.grant_rw {
            out.push(f(
                x,
                FolderMode::Rw,
                "allowed by your organization's policy",
            ));
        }
        for x in &p.grant_rx {
            out.push(f(
                x,
                FolderMode::Rx,
                "allowed by your organization's policy",
            ));
        }
    }
    for x in &i.grant_rw {
        out.push(f(
            x,
            FolderMode::Rw,
            "the agent's own state (sessions, settings, audit)",
        ));
    }
    for x in &i.grant_rx {
        out.push(f(
            x,
            FolderMode::Rx,
            "LUCID's runtime (app files, bun, your shell, git)",
        ));
    }
    out.retain(|x| x.path != i.tmp_dir);
    out
}
