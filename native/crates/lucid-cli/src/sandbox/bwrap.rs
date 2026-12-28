// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Linux backend (`BwrapBackend` of `harness/runs/sandbox_exec.ts`): the start wrapped in bubblewrap.
//!
//! System folders read-only, a new `/proc`, `/dev` and `/tmp`, the home folder and the workspace writable,
//! LUCID's own folders and the start folder read-only, the hidden files and the engine folder covered,
//! empty folders over omp's daemon folders, `/dev/null` over the tokens of other daemons, and no network
//! unless a proxy mediates it.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::folders::{
    OwnFolders, bwrap_host_binds, join, mount_names, read_only_roots, real_or, unique,
};
use super::{ProfileCaps, SandboxCtx, SandboxPlan, daemon_env, kept_read_only, proxy_child_env};

/// The name bubblewrap is looked for by. It is started by the absolute path the lookup gave.
pub const PROGRAM: &str = "bwrap";

/// Whether the bubblewrap at `bin` builds the smallest sandbox on this host and runs `inner` in it, asked once
/// per process (`defaultProbe`). A bwrap that is installed fails this where the host does not let a user make a
/// user namespace. Both are absolute paths and the working folder is `/`, so nothing of the project is started.
pub fn probe(bin: &str, inner: &str) -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        Command::new(bin)
            .current_dir("/")
            .args(["--ro-bind", "/", "/", inner])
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

/// The mounts that keep each of `hidden` that is a file, and the folder `engine_files`, from the child: over a
/// file `/dev/null`, over the folder an empty read-only one, at every name the `mounts` show it under. What they
/// do not show gets none: bubblewrap would make its folders and its name in the sandbox. A name of the folder
/// inside another one is under that one's cover.
fn hide(mounts: &[String], hidden: &[String], engine_files: Option<&str>) -> Vec<String> {
    let files = hidden
        .iter()
        .filter(|p| Path::new(p).is_file())
        .flat_map(|p| mount_names(mounts, p));
    let covers = engine_files.map_or_else(Vec::new, |p| mount_names(mounts, p));
    let folders = covers.iter().filter(|name| {
        let inside = |other: &String| other != *name && Path::new(name).starts_with(other);
        !covers.iter().any(inside)
    });
    // The files first: bubblewrap cannot make the name of one inside a folder that is read-only by then.
    unique(files)
        .into_iter()
        .flat_map(|name| ["--ro-bind".to_owned(), "/dev/null".to_owned(), name])
        .chain(folders.flat_map(|name| {
            [
                "--tmpfs".to_owned(),
                name.clone(),
                "--remount-ro".to_owned(),
                name.clone(),
            ]
        }))
        .collect()
}

/// `/tmp/<name>` when `p` is that folder or lies inside it.
fn tmp_folder(p: &str) -> Option<String> {
    let name = p.strip_prefix("/tmp/")?.split('/').next()?;
    (!name.is_empty()).then(|| format!("/tmp/{name}"))
}

/// Whether the sandbox already shows the folder `p` at that name: a mount of `shown` holds it by path parts, and
/// holds its real path by its own real path, so no link leads out of it.
fn visible(p: &str, shown: &[&str]) -> bool {
    let real = real_or(p);
    shown
        .iter()
        .any(|m| Path::new(p).starts_with(m) && Path::new(&real).starts_with(real_or(m)))
}

/// The plan that runs `argv` inside the bubblewrap at `program` (`BwrapBackend.wrap`).
pub fn wrap(program: &str, argv: &[String], caps: ProfileCaps, ctx: &SandboxCtx) -> SandboxPlan {
    let (home, workspace) = (ctx.home.as_str(), ctx.workspace.as_str());
    let mounted = [
        "/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc", home, workspace,
    ];
    // LUCID's folders as the TypeScript has them, and with the folders only this program adds.
    let (ts_after_home, _) = read_only_roots(&ctx.install_roots, home, workspace, &[]);
    // The folders on the way to a covered folder keep their place and name.
    let covered: Vec<String> = ctx
        .daemon_folders
        .iter()
        .chain(&ctx.engine_files)
        .cloned()
        .collect();
    let (mut after_home, after_workspace) =
        read_only_roots(&kept_read_only(argv, ctx), home, workspace, &covered);
    // The arguments as written plus the real path of the program, so a link that leads outside the mounts is
    // still visible. A path that is not on this host is not an error.
    let mut host_paths = argv.to_vec();
    if let Some(real) = argv
        .first()
        .filter(|bin| bin.starts_with('/'))
        // By its spelling as text, as `realpathSync` takes it.
        .and_then(|bin| std::fs::canonicalize(join(&[bin])).ok())
        .and_then(|real| real.into_os_string().into_string().ok())
    {
        host_paths.push(real);
    }
    let mut opts: Vec<String> = Vec::new();
    let mut put = |items: &[&str]| opts.extend(items.iter().map(|s| (*s).to_owned()));
    put(&[
        "--die-with-parent",
        "--unshare-user-try",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    // An AppImage runs from a folder in /tmp. A folder of the new /tmp could be renamed, a mount cannot.
    let tmp = unique(ts_after_home.roots.iter().filter_map(|p| tmp_folder(p)));
    for p in &tmp {
        put(&["--ro-bind", p, p]);
    }
    for system in ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc"] {
        put(&["--ro-bind-try", system, system]);
    }
    let host_binds = bwrap_host_binds(&host_paths, &mounted);
    // A folder only this program adds is there to be read-only, not to be shown: it gets a mount only where the
    // TypeScript's plan shows it already.
    let shown: Vec<&str> = mounted
        .into_iter()
        .chain(tmp.iter().map(String::as_str))
        .chain(host_binds.iter().skip(1).step_by(3).map(String::as_str))
        .chain(ctx.start_folder.as_deref().filter(|s| !s.is_empty()))
        .collect();
    after_home
        .roots
        .retain(|p| ts_after_home.roots.contains(p) || visible(p, &shown));
    // Before the writable mounts, so a workspace inside the install folder stays writable: the later mount wins.
    opts.extend(host_binds);
    opts.extend(["--bind-try", home, home].map(str::to_owned));
    // Not -try: without LUCID's own folders there is no session.
    opts.extend(own(&after_home));
    opts.extend(["--bind", workspace, workspace].map(str::to_owned));
    opts.extend(own(&after_workspace));
    if let Some(start) = ctx.start_folder.as_deref().filter(|s| !s.is_empty()) {
        opts.extend(["--ro-bind", start, start, "--chdir", start].map(str::to_owned));
    }
    // No network for a profile without it, and none without a proxy to mediate it.
    let mut env = daemon_env(None, home);
    match ctx.proxy.as_ref().filter(|_| caps.can_network) {
        Some(proxy) => {
            env.extend(proxy_child_env(&proxy.http_proxy_url));
            // The proxy answers DNS on port 53: the later mount wins over /etc above.
            if let Some(resolv) = proxy.resolv_conf_path.as_deref().filter(|p| !p.is_empty()) {
                opts.extend(["--ro-bind", resolv, "/etc/resolv.conf"].map(str::to_owned));
            }
        }
        None => opts.push("--unshare-net".to_owned()),
    }
    // After every mount that could show them.
    opts.extend(hide(&opts, &ctx.hidden, ctx.engine_files.as_deref()));
    // An empty folder over each of omp's daemon folders, at every name a mount shows it under.
    let daemons = unique(
        ctx.daemon_folders
            .iter()
            .flat_map(|d| mount_names(&opts, d)),
    );
    opts.extend(
        daemons
            .into_iter()
            .flat_map(|name| ["--tmpfs".to_owned(), name]),
    );
    // The token of a daemon that a variable names.
    opts.extend(hide(&opts, &ctx.daemon_tokens, None));
    // The last mount option: the root holds the folders bwrap makes on the way to each mount.
    opts.extend(["--remount-ro", "/", "--"].map(str::to_owned));
    opts.extend(argv.iter().cloned());
    SandboxPlan {
        cmd: program.to_owned(),
        args: opts,
        env,
    }
}
