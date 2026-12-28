// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The macOS backend (`seatbeltProfile` and `SeatbeltBackend` of `harness/runs/sandbox_exec.ts`): the start
//! wrapped in `sandbox-exec -p <profile>`.
//!
//! The profile allows everything, then takes away the network (all of it, or all but loopback when a proxy
//! mediates it), writing to LUCID's own folders and the start folder, and all use of the hidden files.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::folders::{OwnFolders, read_only_roots, real_or, unique};
use super::{ProfileCaps, SandboxCtx, SandboxPlan, kept_read_only, proxy_child_env};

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
        read_only_roots(&kept_read_only(argv, ctx), &ctx.home, &ctx.workspace);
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
    // After every allow. A folder above a hidden file may not be renamed, which would give the file a path the
    // rule does not name.
    let hidden = unique(ctx.hidden.iter().flat_map(|p| [p.clone(), real_or(p)]));
    lines.extend(
        hidden
            .iter()
            .map(|p| format!("(deny file-read* file-write* (literal {}))", quoted(p))),
    );
    lines.extend(unique(
        hidden
            .iter()
            .flat_map(|p| Path::new(p).ancestors().skip(1))
            .filter_map(Path::to_str)
            .filter(|folder| *folder != "/")
            .map(|folder| format!("(deny file-write-unlink (literal {}))", quoted(folder))),
    ));
    lines.join("\n")
}

/// The plan that runs `argv` under the profile, with the `sandbox-exec` at `program` (`SeatbeltBackend.wrap`).
pub fn wrap(program: &str, argv: &[String], caps: ProfileCaps, ctx: &SandboxCtx) -> SandboxPlan {
    let env = ctx
        .proxy
        .as_ref()
        .filter(|_| caps.can_network)
        .map(|proxy| proxy_child_env(&proxy.http_proxy_url))
        .unwrap_or_default();
    let mut tail = vec!["-p".to_owned(), profile(argv, caps, ctx)];
    tail.extend(argv.iter().cloned());
    SandboxPlan {
        cmd: program.to_owned(),
        args: tail,
        env,
    }
}
