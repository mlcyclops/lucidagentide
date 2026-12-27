// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Linux backend (`BwrapBackend` of `harness/runs/sandbox_exec.ts`): the start wrapped in bubblewrap.
//!
//! System folders read-only, a new `/proc`, `/dev` and `/tmp`, the home folder and the workspace writable,
//! LUCID's own folders and the start folder read-only, and no network unless a proxy mediates it.

use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::folders::{OwnFolders, bwrap_host_binds, read_only_roots, unique};
use super::{ProfileCaps, SandboxCtx, SandboxPlan, kept_read_only, proxy_child_env};

/// The name bubblewrap is looked for by. It is started by the absolute path the lookup gave.
pub const PROGRAM: &str = "bwrap";

/// The absolute path of a bubblewrap that can build a sandbox here, when there is one (`BwrapBackend.available`).
/// A lookup answer that is not an absolute path counts as not found.
pub fn available(
    locate: &dyn Fn(&str) -> Option<String>,
    probe: &dyn Fn(&str) -> bool,
) -> Option<String> {
    locate(PROGRAM).filter(|bin| bin.starts_with('/') && probe(bin))
}

/// Whether `bin` builds the smallest sandbox on this host, asked once per process (`defaultProbe`). A bwrap that
/// is installed fails this where the host does not let a user make a user namespace. The program run inside
/// is named by absolute path and the working folder is `/`, so nothing of the project is started.
pub fn probe(bin: &str) -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        let Some(truth) = ["/usr/bin/true", "/bin/true"]
            .into_iter()
            .find(|p| std::path::Path::new(p).is_file())
        else {
            return false;
        };
        Command::new(bin)
            .current_dir("/")
            .args(["--ro-bind", "/", "/", truth])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// The mount arguments of LUCID's own folders at one step (`bwrapOwn`).
fn own(o: &OwnFolders) -> impl Iterator<Item = String> {
    let pairs = |flag: &'static str, paths: &[String]| {
        paths
            .iter()
            .flat_map(move |p| [flag.to_owned(), p.clone(), p.clone()])
            .collect::<Vec<_>>()
    };
    pairs("--bind", &o.above)
        .into_iter()
        .chain(pairs("--ro-bind", &o.roots))
}

/// `/tmp/<name>` when `p` is that folder or lies inside it.
fn tmp_folder(p: &str) -> Option<String> {
    let name = p.strip_prefix("/tmp/")?.split('/').next()?;
    (!name.is_empty()).then(|| format!("/tmp/{name}"))
}

/// The plan that runs `argv` inside the bubblewrap at `program` (`BwrapBackend.wrap`).
pub fn wrap(program: &str, argv: &[String], caps: ProfileCaps, ctx: &SandboxCtx) -> SandboxPlan {
    let (home, workspace) = (ctx.home.as_str(), ctx.workspace.as_str());
    let mounted = [
        "/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc", home, workspace,
    ];
    let (after_home, after_workspace) =
        read_only_roots(&kept_read_only(argv, ctx), home, workspace);
    // The arguments as written plus the real path of the program, so a link that leads outside the mounts is
    // still visible. A path that is not on this host is not an error.
    let mut host_paths = argv.to_vec();
    if let Some(real) = argv
        .first()
        .filter(|bin| bin.starts_with('/'))
        .and_then(|bin| std::fs::canonicalize(bin).ok())
        .and_then(|real| real.into_os_string().into_string().ok())
    {
        host_paths.push(real);
    }
    let mut opts: Vec<String> = Vec::new();
    let mut put = |items: &[&str]| opts.extend(items.iter().map(|s| (*s).to_owned()));
    put(&[
        "--die-with-parent",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    // An AppImage runs from a folder in /tmp. A folder of the new /tmp could be renamed, a mount cannot.
    for p in unique(after_home.roots.iter().filter_map(|p| tmp_folder(p))) {
        put(&["--ro-bind", &p, &p]);
    }
    for system in ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc"] {
        put(&["--ro-bind-try", system, system]);
    }
    // Before the writable mounts, so a workspace inside the install folder stays writable: the later mount wins.
    opts.extend(bwrap_host_binds(&host_paths, &mounted));
    opts.extend(["--bind-try", home, home].map(str::to_owned));
    // Not -try: without LUCID's own folders there is no session.
    opts.extend(own(&after_home));
    opts.extend(["--bind", workspace, workspace].map(str::to_owned));
    opts.extend(own(&after_workspace));
    if let Some(start) = ctx.start_folder.as_deref().filter(|s| !s.is_empty()) {
        opts.extend(["--ro-bind", start, start, "--chdir", start].map(str::to_owned));
    }
    // No network for a profile without it, and none without a proxy to mediate it.
    let mut env = Vec::new();
    match ctx.proxy.as_ref().filter(|_| caps.can_network) {
        Some(proxy) => {
            env = proxy_child_env(&proxy.http_proxy_url);
            // The proxy answers DNS on port 53: the later mount wins over /etc above.
            if let Some(resolv) = proxy.resolv_conf_path.as_deref().filter(|p| !p.is_empty()) {
                opts.extend(["--ro-bind", resolv, "/etc/resolv.conf"].map(str::to_owned));
            }
        }
        None => opts.push("--unshare-net".to_owned()),
    }
    // The last mount option: the root holds the folders bwrap makes on the way to each mount.
    opts.extend(["--remount-ro", "/", "--"].map(str::to_owned));
    opts.extend(argv.iter().cloned());
    SandboxPlan {
        cmd: program.to_owned(),
        args: opts,
        env,
    }
}
