// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The start through `lucid-appcontainer.exe` (`appContainerArgs` and `AppContainerBackend` of
//! `harness/runs/sandbox_exec.ts`): the helper gives an `AppContainer` the folders it is told, starts the program in it
//! and passes its exit code on.

use std::time::Duration;

use lucid_base::child::run_held;

use super::windows::check_command;
use super::{ProfileCaps, SandboxCtx, SandboxPlan, proxy_child_env};

/// The name of the helper.
pub const PROGRAM: &str = "lucid-appcontainer";

/// The name of the container every session runs in, under both Windows backends (`APPCONTAINER_MONIKER`): the folders
/// and the way to the proxy are given to it.
pub const MONIKER: &str = "LucidAgentIDE.Sandbox.v1";

const MARKER: &str = "lucid-appcontainer-stdio-ok";

/// The plan that starts `argv` through the helper at `helper`.
///
/// Unlike the TypeScript it never passes `--home`: the engine does not either, and the helper would let the session
/// read the whole home folder.
pub fn wrap(helper: &str, argv: &[String], caps: ProfileCaps, ctx: &SandboxCtx) -> SandboxPlan {
    let mut plan = vec!["--workspace".to_owned(), ctx.workspace.clone()];
    let mut add = |flag: &str, path: &String| plan.extend([flag.to_owned(), path.clone()]);
    if let Some(start) = ctx.start_folder.as_ref().filter(|s| !s.is_empty()) {
        add("--start-folder", start);
        add("--grant-rx", start);
    }
    let grants = &ctx.windows;
    grants.rx.iter().for_each(|p| add("--grant-rx", p));
    grants.rw.iter().for_each(|p| add("--grant-rw", p));
    grants.tmp_dir.iter().for_each(|p| add("--grant-rw", p));
    let proxy = ctx.proxy.as_ref().filter(|_| caps.can_network);
    let network = if proxy.is_some() {
        "--loopback-only"
    } else {
        "--deny-network"
    };
    plan.extend([network.to_owned(), "--".to_owned()]);
    plan.extend(argv.iter().cloned());
    let mut env = proxy.map_or_else(Vec::new, |p| proxy_child_env(&p.http_proxy_url));
    if let Some(tmp) = &grants.tmp_dir {
        env.extend(["TEMP", "TMP"].map(|name| (name.to_owned(), tmp.clone())));
    }
    env.extend(grants.env.iter().cloned());
    SandboxPlan {
        cmd: helper.to_owned(),
        args: plan,
        env,
    }
}

/// Whether the helper starts a program in a container here and its output comes back (`appContainerDefaultProbe`).
///
/// The container is given a folder of its own for it. The TypeScript gives it the user's whole folder of temporary
/// files, and what a container is given stays given.
pub(super) fn probe(helper: &str, cmd_exe: &str) -> bool {
    let folder = std::env::temp_dir().join("lucid-appcontainer-probe");
    if std::fs::create_dir_all(&folder).is_err() {
        return false;
    }
    let echo = format!("echo {MARKER}");
    let mut command = check_command(helper);
    command.arg("--workspace").arg(&folder);
    command.args(["--deny-network", "--", cmd_exe, "/c", &echo]);
    run_held(command, Duration::from_secs(60), 1 << 16)
        .is_ok_and(|r| r.code == Some(0) && String::from_utf8_lossy(&r.stdout).contains(MARKER))
}
