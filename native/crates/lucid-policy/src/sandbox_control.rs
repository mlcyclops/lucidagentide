// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/sandbox_control.ts: On/Off control policy for the Windows AppContainer sandbox (pure).

use crate::jsutil::js_trim;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxWindowsMode {
    Auto,
    Off,
}

impl SandboxWindowsMode {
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

#[derive(Debug, Clone, PartialEq)]
pub struct MxcView {
    pub staged: bool,
    pub tier: Option<String>,
    pub prep_needed: Vec<String>,
    pub loopback_needed: bool,
    pub source: Option<String>,
    pub reason: Option<String>,
    pub boot_task: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SandboxControlView {
    pub available: bool,
    pub user_off: bool,
    pub policy_locked: bool,
    pub registered: bool,
    pub folders_locked: bool,
    pub mxc: Option<MxcView>,
}

#[derive(Debug, Clone)]
pub struct SandboxControlInput {
    pub platform: String,
    pub helper_bundled: bool,
    pub mode: Option<SandboxWindowsMode>,
    pub policy_requires_isolation: bool,
    pub registered: bool,
    pub folders_locked: Option<bool>,
    pub mxc: Option<MxcView>,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MxcHostPrepSteps {
    pub system_drive: bool,
    pub null_device: bool,
    pub loopback: bool,
    pub boot_task: bool,
}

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

pub fn user_turned_sandbox_off(
    mode: Option<SandboxWindowsMode>,
    policy_requires_isolation: bool,
) -> bool {
    mode == Some(SandboxWindowsMode::Off) && !policy_requires_isolation
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeRequest {
    Off,
    Auto,
    Unregister,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModeAction {
    SetOff,
    SetOn { register_first: bool },
    Unregister,
    Refuse { reason: String },
}

fn refuse(s: &str) -> ModeAction {
    ModeAction::Refuse {
        reason: s.to_string(),
    }
}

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

pub fn refuse_user_folder_add(v: &SandboxControlView) -> Option<String> {
    if !v.available {
        return Some("the Windows sandbox helper is not available on this host".into());
    }
    if v.folders_locked {
        return Some("your organization manages which folders the sandbox can reach; ask your administrator to add one".into());
    }
    None
}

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

#[derive(Debug, Clone, PartialEq)]
pub struct SkippedEntry {
    pub entry: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PolicyFolderPlan {
    pub grant_rx: Vec<String>,
    pub grant_rw: Vec<String>,
    pub skipped: Vec<SkippedEntry>,
}

pub struct PolicyFolderPlanInput<'a> {
    pub read: Vec<String>,
    pub read_write: Vec<String>,
    pub env: Vec<(String, Option<String>)>,
    pub home: String,
    pub data_root: Option<String>,
    pub is_dir: &'a dyn Fn(&str) -> bool,
}

pub fn policy_folder_plan(i: PolicyFolderPlanInput) -> PolicyFolderPlan {
    let mut plan = PolicyFolderPlan::default();
    let mut seen: Vec<String> = Vec::new();
    let mut take = |entry: &str, rw: bool, plan: &mut PolicyFolderPlan| {
        let skip = |plan: &mut PolicyFolderPlan, why: &str| {
            plan.skipped.push(SkippedEntry {
                entry: entry.to_string(),
                why: why.to_string(),
            })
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
            plan.grant_rw.push(path)
        } else {
            plan.grant_rx.push(path)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderMode {
    Rx,
    Rw,
}

impl FolderMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rx => "rx",
            Self::Rw => "rw",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeFolderView {
    pub path: String,
    pub mode: FolderMode,
    pub why: String,
}

#[derive(Debug, Clone)]
pub struct RuntimeFolderViewInput {
    pub workspace: String,
    pub grant_rx: Vec<String>,
    pub grant_rw: Vec<String>,
    pub tmp_dir: String,
    pub policy: Option<PolicyFolderPlan>,
}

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
