// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The macOS backend (`seatbeltProfile` and `SeatbeltBackend` of `harness/runs/sandbox_exec.ts`): the start
//! wrapped in `sandbox-exec -p <profile>`.
//!
//! The profile allows everything, then takes away the network (all of it, or all but loopback when a proxy
//! mediates it), writing to LUCID's own folders and the start folder, all use of omp's daemon folders but the
//! session's own, of the tokens of other daemons and of the hidden files, and all use of the engine folder.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::folders::{OwnFolders, dirname, join, read_only_roots, real_or, real_place, unique};
use super::{
    ProfileCaps, SandboxCtx, SandboxPlan, daemon, daemon_env, kept_read_only, proxy_child_env,
};

/// The name `sandbox-exec` is looked for by. It is started by the absolute path the lookup gave.
pub const PROGRAM: &str = "sandbox-exec";

/// Where macOS has `sandbox-exec`.
pub const SYSTEM_PATH: &str = "/usr/bin/sandbox-exec";

/// Whether `bin` applies the smallest profile on this host, asked once per process (`seatbeltDefaultProbe`). A
/// process that is itself sandboxed fails this.
pub fn probe(bin: &str) -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        Command::new(bin)
            .current_dir("/")
            .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// `p` as `JSON.stringify` writes a string.
fn quoted(p: &str) -> String {
    serde_json::Value::from(p).to_string()
}

/// The write rules of LUCID's own folders at one step, by real path: Seatbelt sees real paths only.
fn rules(o: &OwnFolders) -> Vec<String> {
    let keep = o
        .above
        .iter()
        .map(|p| format!("(deny file-write-unlink (literal {}))", quoted(&real_or(p))));
    let deny = o
        .roots
        .iter()
        .map(|p| format!("(deny file-write* (subpath {}))", quoted(&real_or(p))));
    unique(keep.chain(deny))
}

/// The folder of the session's own daemon, by its real place.
fn own_daemon(ctx: &SandboxCtx) -> Option<String> {
    ctx.daemon_dir
        .as_deref()
        .filter(|d| !d.is_empty())
        .map(real_place)
}

/// The rules of omp's daemon folders: none of the user's can be used, nor the folder that holds the sessions'
/// own, then the session's own is allowed again. Nor can the token of a daemon that a variable names, whether it
/// is there or not. No folder above one of these may be renamed.
fn daemon_rules(caps: ProfileCaps, ctx: &SandboxCtx) -> Vec<String> {
    let contained = join(&[&ctx.home, ".omp/run/contained"]);
    let denied = unique(
        daemon::denied(&ctx.daemon_folders)
            .chain([&contained])
            .flat_map(|f| [f.clone(), real_place(f)]),
    );
    let mut lines: Vec<String> = denied
        .iter()
        .flat_map(|n| {
            let n = quoted(n);
            [
                format!("(deny file* (subpath {n}))"),
                format!("(deny network-outbound (subpath {n}))"),
            ]
        })
        .collect();
    if let Some(own) = own_daemon(ctx) {
        let (parent, own) = (quoted(dirname(&own)), quoted(&own));
        lines.push(format!("(allow file-read* (literal {parent}))"));
        lines.push(format!("(allow file* (subpath {own}))"));
        if caps.can_network && ctx.proxy.is_some() {
            lines.push(format!("(allow network-outbound (subpath {own}))"));
        }
    }
    let tokens = unique(
        ctx.daemon_tokens
            .iter()
            .flat_map(|t| [t.clone(), real_place(t)]),
    );
    lines.extend(
        tokens
            .iter()
            .map(|n| format!("(deny file* (literal {}))", quoted(n))),
    );
    lines.extend(keep_in_place(&[denied, tokens].concat()));
    lines
}

/// The rules that keep every folder above one of `paths` in its place and name: renaming one would give what
/// lies inside it a path the other rules do not name.
fn keep_in_place(paths: &[String]) -> Vec<String> {
    unique(
        paths
            .iter()
            .flat_map(|p| Path::new(p).ancestors().skip(1))
            .filter_map(Path::to_str)
            .filter(|folder| *folder != "/")
            .map(|folder| format!("(deny file-write-unlink (literal {}))", quoted(folder))),
    )
}

/// The Seatbelt profile for a start of `argv` (`seatbeltProfile`). The later rule wins.
pub fn profile(argv: &[String], caps: ProfileCaps, ctx: &SandboxCtx) -> String {
    let mut lines = vec!["(version 1)".to_owned(), "(allow default)".to_owned()];
    if caps.can_network && ctx.proxy.is_some() {
        // Only loopback, so the proxy is the one way out.
        lines.extend(
            [
                "(deny network-outbound)",
                "(allow network-outbound (remote ip \"localhost:*\"))",
                "(allow network-outbound (remote unix-socket))",
            ]
            .map(str::to_owned),
        );
    } else {
        // No network for a profile without it, and none without a proxy: the network and DNS are cut.
        lines.extend(
            [
                "(deny network*)",
                "(deny mach-lookup (global-name \"com.apple.mDNSResponder\"))",
            ]
            .map(str::to_owned),
        );
    }
    let (after_home, after_workspace) =
        read_only_roots(&kept_read_only(argv, ctx), &ctx.home, &ctx.workspace, &[]);
    if !after_home.roots.is_empty() {
        lines.extend(rules(&after_home));
        lines.push(format!(
            "(allow file-write* (subpath {}))",
            quoted(&real_or(&ctx.workspace))
        ));
        lines.extend(rules(&after_workspace));
    }
    if let Some(start) = ctx.start_folder.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("(deny file-write* (subpath {}))", quoted(start)));
    }
    lines.extend(daemon_rules(caps, ctx));
    // After every allow.
    let hidden = unique(ctx.hidden.iter().flat_map(|p| [p.clone(), real_or(p)]));
    lines.extend(
        hidden
            .iter()
            .map(|p| format!("(deny file-read* file-write* (literal {}))", quoted(p))),
    );
    let engine = unique(
        ctx.engine_files
            .iter()
            .flat_map(|p| [p.clone(), real_place(p)]),
    );
    lines.extend(
        engine
            .iter()
            .map(|p| format!("(deny file* (subpath {}))", quoted(p))),
    );
    lines.extend(keep_in_place(&[hidden, engine].concat()));
    lines.join("\n")
}

/// The plan that runs `argv` under the profile, with the `sandbox-exec` at `program` (`SeatbeltBackend.wrap`).
pub fn wrap(program: &str, argv: &[String], caps: ProfileCaps, ctx: &SandboxCtx) -> SandboxPlan {
    let mut env = daemon_env(own_daemon(ctx), &ctx.home);
    if let Some(proxy) = ctx.proxy.as_ref().filter(|_| caps.can_network) {
        env.extend(proxy_child_env(&proxy.http_proxy_url));
    }
    let mut tail = vec!["-p".to_owned(), profile(argv, caps, ctx)];
    tail.extend(argv.iter().cloned());
    SandboxPlan {
        cmd: program.to_owned(),
        args: tail,
        env,
    }
}
