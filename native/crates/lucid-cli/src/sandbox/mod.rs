// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sandbox the omp child starts in (`harness/runs/sandbox_exec.ts`).
//!
//! [`resolve_backend`] picks what this host can do: bubblewrap on Linux ([`bwrap`]), Seatbelt on macOS
//! ([`seatbelt`]), each only when a real probe run passes, else a passthrough that the caller must disclose
//! with [`sandbox_disclosure`]. Under a managed policy that requires isolation there is no passthrough: the
//! answer is a refusal. [`wrap_for_profile`] is the one place that decides whether a start may happen, and
//! returns the program, arguments and environment to start.
//!
//! The sandbox program is started by the absolute path it was found and probed at, never by a bare name.
//!
//! Windows has no backend here: the answer there is the disclosed passthrough, the refusal under a policy that
//! requires isolation, or a refusal when a `lucid-appcontainer` helper is installed, which this program cannot
//! start.

pub mod bwrap;
pub mod folders;
pub mod seatbelt;

use folders::{dirname, join, path_covered, real_or, unique};
use lucid_base::exe_path::{is_executable, is_fully_qualified, program_path};
use lucid_policy::managed_config::{managed_config, managed_require_isolation};

use crate::repo::Env;

/// What a session may do (`ProfileCaps` of `harness/runs/profiles.ts`, without omp's own isolation mode, which
/// the sandbox does not read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct ProfileCaps {
    /// May write files.
    pub can_write: bool,
    /// May run programs.
    pub can_exec: bool,
    /// May reach the network.
    pub can_network: bool,
}

impl ProfileCaps {
    /// `caps("trusted-local")`: the session a person starts in a terminal.
    pub const TRUSTED_LOCAL: Self = Self {
        can_write: true,
        can_exec: true,
        can_network: true,
    };
}

/// The running egress proxy, as far as the sandbox steers a child at it (`SandboxProxy`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct SandboxProxy {
    /// `http://host:port` of the proxy.
    pub http_proxy_url: String,
    /// The `resolv.conf` that names the proxy, present only when the proxy answers DNS on port 53.
    pub resolv_conf_path: Option<String>,
}

/// The folders and the proxy of one start (`SandboxCtx`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct SandboxCtx {
    /// The workspace the agent works in: writable.
    pub workspace: String,
    /// The folder the program starts in: readable, not writable. `None`: it starts where the caller starts it.
    pub start_folder: Option<String>,
    /// The user's home folder: writable.
    pub home: String,
    /// The proxy that mediates the network. `None`: no network.
    pub proxy: Option<SandboxProxy>,
    /// LUCID's own folders ([`folders::install_folders`]): readable, not writable, except a workspace that is
    /// one or lies inside one.
    pub install_roots: Vec<String>,
    /// More folders that are readable and not writable: those of the programs the next start trusts (omp, Bun,
    /// the scanner's Python and its folder).
    pub read_only: Vec<String>,
    /// Absolute paths of files the child must not read or write, whatever folder holds them. A file that does
    /// not exist at the start is not covered by bubblewrap. A relative path or a folder is a refusal. Only a
    /// backend that contains the child can hide a file: the passthrough does not.
    pub hidden: Vec<String>,
}

/// The folders a plan keeps read-only: LUCID's own, the caller's, and the folder of the program a start names
/// when it lies inside the home folder, which is writable. A folder that is the home folder or holds it is left
/// out.
pub(crate) fn kept_read_only(argv: &[String], ctx: &SandboxCtx) -> Vec<String> {
    let mut roots = ctx.install_roots.clone();
    roots.extend(ctx.read_only.iter().cloned());
    if let Some(bin) = argv.first().filter(|bin| bin.starts_with('/')) {
        // The home folder by both its names: a link to the program may lead back into it by the real one.
        let homes = [ctx.home.clone(), real_or(&ctx.home)];
        for path in [bin.clone(), real_or(bin)] {
            let folder = dirname(&path);
            if path_covered(folder, &homes) && !homes.iter().any(|h| path_covered(h, &[folder])) {
                roots.push(folder.to_owned());
            }
        }
    }
    unique(roots)
}

/// What to start (`SandboxPlan`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct SandboxPlan {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Variables set over the caller's environment.
    pub env: Vec<(String, String)>,
}

/// The variables that send a contained child's requests to the proxy (`proxyChildEnv`). Loopback is not proxied.
pub fn proxy_child_env(http_proxy_url: &str) -> Vec<(String, String)> {
    const NO_PROXY: &str = "localhost,127.0.0.1,::1";
    let via_proxy = [
        "https_proxy",
        "http_proxy",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "all_proxy",
        "ALL_PROXY",
        "PI_PROXY",
    ];
    via_proxy
        .into_iter()
        .map(|name| (name, http_proxy_url))
        .chain([("no_proxy", NO_PROXY), ("NO_PROXY", NO_PROXY)])
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// How a start is contained (`SandboxBackend`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backend {
    /// Linux bubblewrap, at this absolute path.
    Bwrap(String),
    /// macOS Seatbelt: `sandbox-exec`, at this absolute path.
    Seatbelt(String),
    /// Not contained: the same start, which the caller must disclose.
    Noop,
}

impl Backend {
    /// The name the TypeScript gives it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Bwrap(_) => "bwrap",
            Self::Seatbelt(_) => "seatbelt",
            Self::Noop => "noop",
        }
    }

    /// Whether the operating system contains the child.
    pub fn isolates(&self) -> bool {
        !matches!(self, Self::Noop)
    }
}

/// The backend of this host.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct Resolved {
    /// The backend.
    pub backend: Backend,
    /// The passthrough is in use: the caller must print [`sandbox_disclosure`].
    pub disclosed: bool,
}

/// The backend of this host, or why there is none under a policy that requires one (`BackendResolution`).
pub type BackendResolution = Result<Resolved, String>;

/// The inputs of [`resolve_backend`] (`ResolveBackendOpts`).
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct ResolveOpts<'a> {
    /// Node's `process.platform`: `linux`, `darwin`, `win32`.
    pub platform: &'a str,
    /// The managed policy requires isolation: no backend is a refusal, never a passthrough.
    pub require_isolation: bool,
    /// Where a program named by its bare name is.
    pub locate: &'a dyn Fn(&str) -> Located,
    /// Whether the program can build a sandbox here. `None`: the platform's real probe run.
    pub probe: Option<&'a dyn Fn(&str) -> bool>,
    /// The absolute path of the program the bwrap probe runs inside the sandbox. `None`: `true` as
    /// [`ResolveOpts::locate`] finds it, else `/usr/bin/true` or `/bin/true`.
    pub inner_program: Option<&'a dyn Fn() -> Option<String>>,
}

impl std::fmt::Debug for ResolveOpts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolveOpts")
            .field("platform", &self.platform)
            .field("require_isolation", &self.require_isolation)
            .finish_non_exhaustive()
    }
}

/// Where a lookup found a program.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Located {
    /// At this absolute path, where the current user cannot change it.
    At(String),
    /// Only at this path, where a project or an agent can put a program: a relative folder of PATH, or a file or
    /// folder the current user can write to.
    Untrusted(String),
    /// Nowhere.
    Missing,
}

const REQUIRED: &str = "managed policy requires runtime isolation, but";
const REFUSING: &str = "refusing rather than starting without runtime isolation";

/// Why `platform` has no backend, for a policy that requires one. `installed`: its sandbox program is there and
/// cannot build a sandbox.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one yes or no of the host"
)]
fn refusal(platform: &str, installed: bool) -> String {
    let why = match platform {
        "linux" if installed => {
            "bwrap cannot create a user namespace on this host - Ubuntu/Debian 24.04+ block unprivileged user namespaces via AppArmor (allow with `sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`, or ship an AppArmor profile for bwrap)"
        }
        "linux" => "bwrap is not installed (install bubblewrap)",
        "darwin" if installed => {
            "sandbox-exec cannot apply a Seatbelt profile in this environment - this process is itself running under a sandbox (nested profiles are not permitted); launch LUCID from Finder or an unsandboxed shell"
        }
        "darwin" => "sandbox-exec is not available (macOS Seatbelt)",
        "win32" => {
            "the lucid-appcontainer helper is not installed (Windows AppContainer; `<repo>/bin/lucid-appcontainer.exe`, built by `make build-appcontainer`)"
        }
        other => return format!("{REQUIRED} no sandbox backend exists for {other} yet"),
    };
    format!("{REQUIRED} {why}")
}

/// The helper that contains a child on Windows, which this program does not start.
const WINDOWS_HELPER: &str = "lucid-appcontainer";

/// The absolute path `bin` was found at, `None` when it is nowhere.
///
/// A program that is only where a project or an agent can put one is a refusal: it is not started, and a start
/// without it would not be contained.
fn trusted(opts: &ResolveOpts<'_>, bin: &str) -> Result<Option<String>, String> {
    match (opts.locate)(bin) {
        Located::At(path) if is_fully_qualified(&path, opts.platform) => Ok(Some(path)),
        Located::At(path) | Located::Untrusted(path) => Err(format!(
            "{bin} was found only at {path}, where a project or an agent can put a program (a relative folder of PATH, or a file or folder you can write to) - {REFUSING}"
        )),
        Located::Missing => Ok(None),
    }
}

/// Whether the bubblewrap at `bin` builds a sandbox here.
fn bwrap_works(opts: &ResolveOpts<'_>, bin: &str) -> Result<bool, String> {
    let inner = opts.inner_program.map_or_else(
        || {
            let found = match (opts.locate)("true") {
                Located::At(path) if path.starts_with('/') => Some(path),
                _ => None,
            };
            let fixed = || {
                ["/usr/bin/true", "/bin/true"]
                    .into_iter()
                    .find(|p| std::path::Path::new(p).is_file())
            };
            found.or_else(|| fixed().map(str::to_owned))
        },
        |find| find(),
    );
    let Some(inner) = inner.filter(|p| p.starts_with('/')) else {
        return Err(format!(
            "bwrap is installed ({bin}) and there is no `true` program to try it with (looked in the absolute folders of PATH, /usr/bin and /bin) - {REFUSING}"
        ));
    };
    Ok(opts
        .probe
        .map_or_else(|| bwrap::probe(bin, &inner), |probe| probe(bin)))
}

/// The backend for this platform (`resolveBackend`).
///
/// # Errors
/// The reason, when the policy requires isolation and no backend works here. With or without such a policy:
/// when the sandbox program is only where a project or an agent can put one, when bubblewrap is there and
/// cannot be tried, and on Windows when the `lucid-appcontainer` helper is installed.
pub fn resolve_backend(opts: &ResolveOpts<'_>) -> BackendResolution {
    let isolating = |backend| {
        Ok(Resolved {
            backend,
            disclosed: false,
        })
    };
    let mut installed = false;
    if opts.platform == "linux"
        && let Some(bin) = trusted(opts, bwrap::PROGRAM)?
    {
        if bwrap_works(opts, &bin)? {
            return isolating(Backend::Bwrap(bin));
        }
        installed = true;
    }
    if opts.platform == "darwin"
        && let Some(bin) = trusted(opts, seatbelt::PROGRAM)?
    {
        if opts.probe.unwrap_or(&seatbelt::probe)(&bin) {
            return isolating(Backend::Seatbelt(bin));
        }
        installed = true;
    }
    if opts.platform == "win32"
        && let Located::At(helper) | Located::Untrusted(helper) = (opts.locate)(WINDOWS_HELPER)
    {
        return Err(format!(
            "the lucid-appcontainer helper is installed ({helper}) and this program cannot start it - {REFUSING}"
        ));
    }
    if opts.require_isolation {
        return Err(refusal(opts.platform, installed));
    }
    Ok(Resolved {
        backend: Backend::Noop,
        disclosed: true,
    })
}

/// Node's `process.platform` of this build.
pub fn host_platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}

/// Whether the managed policy in force requires isolation (`managedRequireIsolation(managedConfig().config)`).
/// A policy that is present and cannot be used requires it.
pub fn require_isolation() -> bool {
    managed_require_isolation(managed_config().policy.config())
}

/// Where the program `bin` of a sandbox is on this machine.
///
/// `sandbox-exec` counts only where macOS has it. Any other program is looked for in the folders of `env`'s
/// PATH, and the first one that can be trusted is the answer: it is in an absolute folder, and neither that
/// folder, the file nor the file's folder (real paths) can be written by the current user, a group or others.
/// For root they must belong to root, be closed to group and others, and lie outside the home folder `home`,
/// which is writable inside the sandbox. A program that is only somewhere else is [`Located::Untrusted`].
/// The answer names the folder by its real path, so no link on the way to it can be pointed elsewhere.
pub fn locate_program(bin: &str, env: &Env, home: &str, platform: &str) -> Located {
    if bin == seatbelt::PROGRAM {
        let there = is_executable(seatbelt::SYSTEM_PATH, platform);
        return if there {
            Located::At(seatbelt::SYSTEM_PATH.to_owned())
        } else {
            Located::Missing
        };
    }
    if platform == "win32" {
        return program_path(bin, env, platform, is_executable)
            .map_or(Located::Missing, Located::At);
    }
    let mut untrusted = None;
    for dir in env.get("PATH").map_or("", String::as_str).split(':') {
        // An empty entry is the working folder.
        let candidate = join(&[if dir.is_empty() { "." } else { dir }, bin]);
        if !is_executable(&candidate, platform) {
            continue;
        }
        if dir.starts_with('/')
            && let Some(trusted) = trusted_at(dir, bin, home)
        {
            return Located::At(trusted);
        }
        untrusted.get_or_insert(candidate);
    }
    untrusted.map_or(Located::Missing, Located::Untrusted)
}

/// The path to start `bin` of the folder `dir` by, when the current user can change neither it nor what it
/// leads to.
#[cfg(unix)]
fn trusted_at(dir: &str, bin: &str, home: &str) -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;
    let euid = rustix::process::geteuid().as_raw();
    let folder = std::fs::canonicalize(dir).ok()?;
    let file = std::fs::canonicalize(folder.join(bin)).ok()?;
    let home = real_or(home);
    let safe = [folder.as_path(), file.as_path(), file.parent()?]
        .into_iter()
        .all(|path| {
            let in_home = euid == 0 && home.len() > 1 && path.starts_with(&home);
            !in_home && std::fs::metadata(path).is_ok_and(|m| out_of_reach(m.uid(), m.mode(), euid))
        });
    if !safe {
        return None;
    }
    Some(join(&[folder.to_str()?, bin]))
}

/// No owner can be asked here, so nothing is trusted.
#[cfg(not(unix))]
fn trusted_at(_: &str, _: &str, _: &str) -> Option<String> {
    None
}

/// Whether the user `euid` cannot write a file or folder of this owner and mode: it is closed to group and
/// others, and it belongs to somebody else. Root can write anything, so for root it must be root's own.
#[cfg(unix)]
fn out_of_reach(owner: u32, mode: u32, euid: u32) -> bool {
    mode & 0o022 == 0 && if euid == 0 { owner == 0 } else { owner != euid }
}

/// The backend of this machine (`liveSandboxResolution` of `harness/launcher/lucid_acp.ts`): this platform, the
/// sandbox program as [`locate_program`] finds it for `env` and the home folder `home`, the real probe run and
/// the managed policy.
///
/// # Errors
/// As [`resolve_backend`].
pub fn live_resolution(env: &Env, home: &str) -> BackendResolution {
    let platform = host_platform();
    resolve_backend(&ResolveOpts {
        platform,
        require_isolation: require_isolation(),
        locate: &|bin| locate_program(bin, env, home, platform),
        probe: None,
        inner_program: None,
    })
}

/// The line that says a start is not contained (`sandboxDisclosure`): the same bytes for every caller.
pub fn sandbox_disclosure(platform: &str) -> String {
    format!(
        "[sandbox] exec is NOT runtime-isolated on this platform ({platform}) - no sandbox backend available. The argv gate + in-process scanner gate still apply (ADR-0157 P-SANDBOX.1; Linux bwrap + macOS Seatbelt lead; Windows needs a WORKING container runtime - the MXC executor (ADR-0441) or the lucid-appcontainer helper - and neither is staged here, or both failed their containment probe)."
    )
}

/// Whether a start happens, and how (`SandboxDecision`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SandboxDecision {
    /// Start the plan.
    Spawn {
        /// What to start.
        plan: SandboxPlan,
        /// The operating system contains the child.
        isolated: bool,
        /// Not contained: the caller must print [`sandbox_disclosure`].
        disclosed: bool,
    },
    /// Do not start.
    Refuse {
        /// Why.
        reason: String,
    },
}

/// The one decision at a start (`wrapForProfile`). It refuses when there is no backend under a policy that
/// requires one, when the profile may not run programs, and when the profile has no network and nothing can
/// cut it.
pub fn wrap_for_profile(
    argv: &[String],
    caps: ProfileCaps,
    ctx: &SandboxCtx,
    resolution: &BackendResolution,
) -> SandboxDecision {
    let refuse = |reason: &str| SandboxDecision::Refuse {
        reason: reason.to_owned(),
    };
    let resolved = match resolution {
        Ok(resolved) => resolved,
        Err(reason) => return refuse(reason),
    };
    if !caps.can_exec {
        return refuse(
            "profile forbids exec (canExec=false) - refusing to spawn an exec-capable agent process",
        );
    }
    let backend = &resolved.backend;
    if !caps.can_network && !backend.isolates() {
        return refuse(
            "profile requires network isolation (canNetwork=false) but no isolating backend is available - refusing rather than running networked (fail-closed)",
        );
    }
    let Some((cmd, rest)) = argv.split_first() else {
        return refuse("there is no program to start");
    };
    let unhideable = |p: &&String| !p.starts_with('/') || std::path::Path::new(p).is_dir();
    if let Some(path) = ctx.hidden.iter().find(unhideable) {
        return refuse(&format!(
            "{path} cannot be hidden: only a file named by an absolute path can - refusing to start"
        ));
    }
    let plan = match backend {
        Backend::Bwrap(bin) => bwrap::wrap(bin, argv, caps, ctx),
        Backend::Seatbelt(bin) => seatbelt::wrap(bin, argv, caps, ctx),
        Backend::Noop => SandboxPlan {
            cmd: cmd.clone(),
            args: rest.to_vec(),
            env: Vec::new(),
        },
    };
    SandboxDecision::Spawn {
        plan,
        isolated: backend.isolates(),
        disclosed: resolved.disclosed,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod differential;

#[cfg(test)]
mod differential_selftest;
