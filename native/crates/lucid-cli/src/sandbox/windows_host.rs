// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What this Windows machine has to contain a session with, and what a session here is given
//! (`resolveAgentSandbox` and `agentSandboxCtx` of `desktop/acp_backend.ts`, `mxcHost` and `mxcOffer` of
//! `desktop/mxc_runtime.ts`).
//!
//! The helper and the executor run outside every sandbox, so both are taken only from LUCID's own folder, and only when
//! `lookup::distrust` has nothing against them. Not from PATH, `LUCID_MXC_DIR` or `~/.omp`.

use std::cell::LazyCell;
use std::path::Path;
use std::time::Duration;

use lucid_base::child::run_held;
use lucid_base::exe_path::system32_exe;
use lucid_policy::managed_config::{
    env_value, managed_config, managed_sandbox_folders, managed_sandbox_locks_on, who_can_change,
};
use lucid_policy::sandbox_control::{
    PolicyFolderPlan, PolicyFolderPlanInput, SandboxWindowsMode, data_root_refusal,
    policy_folder_plan, user_turned_sandbox_off,
};
use serde_json::Value;

use super::appcontainer::{self, MONIKER};
use super::lookup::{self, Located, locate_program};
use super::mxc::{self, Mxc, MxcTier};
use super::win_grants::{
    Runtime, WindowsGrants, carried_env, git_root, omp_shell_path, path_with, runtime_grants,
};
use super::win_paths::{below, join, overlap};
use super::windows::{
    Fallback, FallbackKind, Requirement, Runtimes, check_command, place, resolve,
};
use super::{BackendResolution, require_isolation};
use crate::data_root::engine_root_on_disk;
use crate::preflight::arch;
use crate::repo::{Env, is_rust_package, process_env, repo_root};
use crate::start_folder::{is_absolute, real_path};

/// Windows' own command interpreter, for the smallest container.
fn cmd_exe(env: &Env) -> String {
    system32_exe("cmd.exe", env)
}

/// Whether the containers may reach this machine's own ports, where the proxy listens (`loopbackExempted`). An answer
/// that cannot be had is no.
fn loopback_exempted(env: &Env) -> bool {
    let mut command = check_command(&system32_exe("CheckNetIsolation.exe", env));
    command.args(["LoopbackExempt", "-s"]);
    run_held(command, Duration::from_secs(30), 1 << 20).is_ok_and(|r| {
        let listed = String::from_utf8_lossy(&r.stdout).to_lowercase();
        r.code == Some(0) && listed.contains(&MONIKER.to_lowercase())
    })
}

/// Whether the user turned the sandbox off in the Security panel. The switch counts only from a data folder outside
/// `~/.omp`, which a session may write.
fn user_off(data_root: Option<&str>, home: &str) -> bool {
    let off = || {
        let root =
            data_root.filter(|r| !overlap(&real_path(r), &real_path(&join(&[home, ".omp"]))))?;
        let text = std::fs::read_to_string(join(&[root, "lucid-gui.json"])).ok()?;
        let settings: Value = serde_json::from_str(&text).ok()?;
        (settings.get("sandboxWindowsMode")?.as_str()? == "off").then_some(SandboxWindowsMode::Off)
    };
    user_turned_sandbox_off(
        off(),
        managed_sandbox_locks_on(managed_config().policy.config()),
    )
}

/// The folders the organization's policy gives every session (`managedPolicyFolderPlan`).
fn policy_folders(env: &Env, home: &str, data_root: Option<&str>) -> PolicyFolderPlan {
    let folders = managed_sandbox_folders(managed_config().policy.config());
    policy_folder_plan(PolicyFolderPlanInput {
        read: folders.read,
        read_write: folders.read_write,
        env: env
            .iter()
            .map(|(k, v)| (k.clone(), Some(v.clone())))
            .collect(),
        home: home.to_owned(),
        data_root: data_root.map(str::to_owned),
        is_dir: &|p| Path::new(p).is_dir(),
    })
}

/// Why one of `paths`, which run or decide what runs outside every sandbox, is not trusted, or `None`.
fn untrusted(paths: &[String], writable: &[String]) -> Option<String> {
    let owner = std::env::current_exe().and_then(|exe| who_can_change(&exe));
    let own = owner.map(|w| w.owner).unwrap_or_default();
    paths.iter().find_map(|path| {
        let real = real_path(path);
        let facts = who_can_change(Path::new(&real)).map_err(|e| e.to_string());
        lookup::distrust(&real, facts, &own, writable)
    })
}

/// What the helper at `<repo>/bin` runs outside every sandbox. In a package it starts a script on the package's Bun; in
/// a checkout both are compiled into it.
fn helper_parts(repo: &str, helper: &str) -> Vec<String> {
    let at = |parts: &[&str]| join(&[&[repo], parts].concat());
    let mut parts = vec![helper.to_owned(), at(&["bin"]), repo.to_owned()];
    if is_rust_package(repo) {
        parts.extend([
            at(&["tools"]),
            at(&["tools", "appcontainer"]),
            at(&["tools", "appcontainer", "lucid_appcontainer.ts"]),
            at(&["tools", "appcontainer", "empty_bunfig.toml"]),
            at(&["tools", "appcontainer", "empty_tsconfig.json"]),
            at(&["desktop"]),
            at(&["desktop", "exe_path.ts"]),
            at(&["..", "runtimes"]),
            at(&["..", "runtimes", "bun.exe"]),
            at(&[".."]),
        ]);
    }
    parts
}

/// The executor of this machine, or why it is not offered (`mxcHost`, `mxcOffer`), and why it is not trusted.
fn find_mxc(
    repo: &str,
    requests: String,
    writable: &[String],
    exempted: &dyn Fn() -> bool,
) -> (Result<Mxc, Option<Fallback>>, Option<String>) {
    use FallbackKind as K;
    let no = |kind, detail: String| (Err(Some(Fallback::new(kind, detail))), None);
    let platform = format!("win32-{}", arch());
    // <resources>/mxc of the package, else what `bun run mxc` puts in the checkout.
    let root = if is_rust_package(repo) {
        ".."
    } else {
        "desktop"
    };
    let dir = join(&[repo, root, "mxc", &platform]);
    let pins = mxc::pins(&platform);
    if pins.is_empty()
        || !pins
            .iter()
            .all(|(name, ..)| Path::new(&join(&[&dir, name])).exists())
    {
        return no(
            K::MxcNotStaged,
            format!(
                "MXC not staged at {dir} (bundle <resources>/mxc, or `bun run mxc` for a dev stage)"
            ),
        );
    }
    let exe = join(&[&dir, "wxc-exec.exe"]);
    let parts = [
        exe.clone(),
        dir.clone(),
        join(&[repo, root, "mxc"]),
        join(&[repo, root]),
        repo.to_owned(),
    ];
    if let Some(why) = untrusted(&parts, writable) {
        let refused = Fallback::new(K::MxcRefused, format!("MXC executor refused: {why}"));
        return (Err(Some(refused)), Some(why));
    }
    if let Some(why) = mxc::not_pinned(&dir, &platform) {
        return no(K::MxcRefused, format!("MXC executor refused: {why}"));
    }
    let Some(probed) = mxc::read_probe(&exe) else {
        return no(K::MxcNoProbe, format!("MXC --probe did not answer ({exe})"));
    };
    if !probed.prep_needed.is_empty() {
        return no(
            K::MxcPrepPending,
            format!(
                "MXC staged but host prep pending: {}",
                probed.prep_needed.join(", ")
            ),
        );
    }
    let tier = probed.tier;
    if tier != MxcTier::BaseContainer && !exempted() {
        return no(
            K::MxcLoopback,
            format!(
                "MXC staged ({}) but the loopback exemption for {MONIKER} is not registered, so a network-on session cannot reach the egress proxy",
                tier.name()
            ),
        );
    }
    (
        Ok(Mxc {
            exe,
            tier,
            requests,
        }),
        None,
    )
}

/// The helper of this installation, or why it is not offered, and why it is not trusted.
fn find_helper(
    repo: &str,
    home: &str,
    workspace: &str,
    writable: &[String],
    exempted: &dyn Fn() -> bool,
) -> (Result<String, Option<Fallback>>, Option<String>) {
    let helper = join(&[repo, "bin", "lucid-appcontainer.exe"]);
    if !Path::new(&helper).exists() {
        // The TypeScript starts one from PATH, a folder of which the session may write.
        let path = env_value("PATH").unwrap_or_default();
        let other = match locate_program(appcontainer::PROGRAM, &path, home, workspace, "win32") {
            Located::At { path, .. } | Located::Untrusted(path) => Some(format!(
                "lucid-appcontainer is on PATH ({path}), and only the one in LUCID's own folder ({helper}) is started"
            )),
            Located::Missing => None,
        };
        return (Err(None), other);
    }
    if let Some(why) = untrusted(&helper_parts(repo, &helper), writable) {
        return (Err(None), Some(why));
    }
    if !exempted() {
        let detail = format!(
            "lucid-appcontainer helper bundled but its loopback exemption is not registered; enable it once from an elevated shell: \"{helper}\" --register-loopback"
        );
        return (
            Err(Some(Fallback::new(FallbackKind::HelperLoopback, detail))),
            None,
        );
    }
    (Ok(helper), None)
}

/// The container of a session of this machine in `workspace`.
pub(super) fn resolution(home: &str, workspace: &str) -> BackendResolution {
    let cmd = cmd_exe(&process_env());
    resolution_by(
        home,
        workspace,
        &|mxc| mxc::round_trip(mxc, &cmd),
        &|helper| appcontainer::probe(helper, &cmd),
    )
}

/// [`resolution`] with every container that is there taken for one that works: nothing is started to try it.
pub(super) fn resolution_untried(home: &str, workspace: &str) -> BackendResolution {
    resolution_by(home, workspace, &|_| Ok(()), &|_| true)
}

fn resolution_by(
    home: &str,
    workspace: &str,
    mxc_works: &dyn Fn(&Mxc) -> Result<(), String>,
    helper_works: &dyn Fn(&str) -> bool,
) -> BackendResolution {
    let env = process_env();
    let repo = repo_root()?;
    let data_root = engine_root_on_disk(&env, home);
    let data_root = data_root.as_deref();
    let found = if user_off(data_root, home) {
        let off = "you turned the Windows sandbox off in the Security panel";
        Runtimes {
            mxc: Err(Some(Fallback::new(FallbackKind::UserOff, off))),
            helper: Err(None),
            untrusted: None,
        }
    } else {
        let mut writable = vec![workspace.to_owned(), join(&[home, ".omp"])];
        writable.extend(policy_folders(&env, home, data_root).grant_rw);
        let writable: Vec<String> = writable.iter().map(|p| real_path(p)).collect();
        let exempted = LazyCell::new(|| loopback_exempted(&env));
        let exempted = || *exempted;
        let local = env
            .get("LOCALAPPDATA")
            .filter(|l| !l.is_empty())
            .cloned()
            .unwrap_or_else(|| join(&[home, "AppData", "Local"]));
        let requests = mxc::request_dir(data_root, &local, home);
        let (mxc, distrusted) = find_mxc(repo, requests, &writable, &exempted);
        let (helper, also) = find_helper(repo, home, workspace, &writable, &exempted);
        Runtimes {
            mxc,
            helper,
            untrusted: distrusted.or(also),
        }
    };
    let required = if require_isolation() {
        Requirement::Isolation
    } else {
        Requirement::None
    };
    resolve(&found, mxc_works, helper_works, required)
}

/// The shell omp's settings `yml` name, by its real place (`pinnedShell`): `None` when no such file is there, or when it
/// lies in one of `given`, the folders a session is given anyway.
pub(super) fn pinned_shell(yml: &str, given: &[&str]) -> Option<String> {
    let named = omp_shell_path(yml).filter(|s| is_absolute("win32", s))?;
    let there = Path::new(&named).is_file();
    let real = there.then(|| place(&named))?;
    let given = given.iter().any(|folder| below(&real, &place(folder)));
    (!given).then_some(real)
}

/// Why a start with these folders is refused when one of them, by its name or by its real place, would let the session
/// reach LUCID's data folder.
pub(super) fn data_refusal(
    workspace: &str,
    grants: &WindowsGrants,
    data_root: Option<&str>,
) -> Option<String> {
    let real = |folders: &[String]| folders.iter().map(|p| place(p)).collect::<Vec<_>>();
    data_root_refusal(workspace, &grants.rw, &grants.rx, data_root).or_else(|| {
        data_root_refusal(
            &place(workspace),
            &real(&grants.rw),
            &real(&grants.rx),
            data_root.map(place).as_deref(),
        )
    })
}

/// Why the folder of temporary files `tmp` is not given to a session, or `None` when it is, by its real place, in
/// omp's folder `omp`.
pub(super) fn tmp_refusal(tmp: &str, omp: &str) -> Option<String> {
    let real = place(tmp);
    (!below(&real, &place(omp))).then(|| {
        format!("the sandbox's folder of temporary files, {tmp}, leads to {real}: delete that link")
    })
}

/// What [`grants`] is asked for.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "built by the start")]
pub struct GrantsAsk<'a> {
    /// The repo root.
    pub repo: &'a str,
    /// The user's home folder.
    pub home: &'a str,
    /// The workspace, an absolute path.
    pub workspace: &'a str,
    /// The Bun omp runs on.
    pub bun: Option<&'a str>,
    /// The omp that is started.
    pub omp: Option<&'a str>,
    /// The session's environment.
    pub env: &'a Env,
}

/// The folders and variables of a session in a container here. The folders a user gave the chat are not among them: they
/// were given to the app's agent, not to one in a terminal.
///
/// # Errors
/// A folder holds LUCID's own data, which no session is given.
pub fn grants(ask: &GrantsAsk<'_>) -> Result<WindowsGrants, String> {
    let GrantsAsk {
        repo, home, env, ..
    } = *ask;
    let omp_home = join(&[home, ".omp"]);
    let config = std::fs::read_to_string(join(&[&omp_home, "agent", "config.yml"]));
    let shell = config
        .ok()
        .and_then(|yml| pinned_shell(&yml, &[ask.workspace, &omp_home]));
    let list = |folder: &str| {
        let names = std::fs::read_dir(folder).into_iter().flatten();
        names
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect()
    };
    let git = git_root(env, &|p| Path::new(p).exists(), &list);
    let mut grants = runtime_grants(&Runtime {
        repo,
        home,
        bun: ask.bun,
        omp: ask.omp,
        shell: shell.as_deref(),
        git: git.as_deref(),
    });
    let data_root = engine_root_on_disk(env, home);
    let policy = policy_folders(env, home, data_root.as_deref());
    grants.rx.extend(policy.grant_rx);
    grants.rw.extend(policy.grant_rw);
    if let Some(refused) = data_refusal(ask.workspace, &grants, data_root.as_deref()) {
        return Err(refused);
    }
    if let Some(tmp) = &grants.tmp_dir {
        // Without it no container starts, which the check of the agent then says.
        let _ = std::fs::create_dir_all(tmp);
        if let Some(refused) = tmp_refusal(tmp, &omp_home) {
            return Err(refused);
        }
    }
    let path = env.get("PATH").map_or("", String::as_str);
    grants.env = carried_env(env);
    let mut set = |name: &str, value: String| {
        grants.env.retain(|(n, _)| n != name);
        grants.env.push((name.to_owned(), value));
    };
    // The git a session can start is the one that asks the engine.
    set(
        "PATH",
        path_with(path, &join(&[repo, "tools", "git-broker"])),
    );
    set(
        "OMP_DAEMON_DIR",
        join(&[home, ".omp", "run", "daemon-contained"]),
    );
    set("OMP_DAEMON_TCP", " ".to_owned());
    Ok(grants)
}
