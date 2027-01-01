// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sandbox the omp child starts in (`harness/runs/sandbox_exec.ts`).
//!
//! [`resolve_backend`] picks what this host can do: bubblewrap on Linux ([`bwrap`]), Seatbelt on macOS
//! ([`seatbelt`]), each only when a real probe run passes, else a passthrough that the caller must disclose
//! with [`sandbox_disclosure`]. Under a managed policy that requires isolation there is no passthrough: the
//! answer is a refusal. [`wrap_for_profile`] is the one place that decides whether a start may happen, and
//! returns the program, arguments and environment to start. A contained start never sees the folder of the
//! engines' token files (ADR-R014).
//!
//! The sandbox program is started by the absolute path it was found and probed at, never by a bare name.
//!
//! Windows has two: the MXC executor ([`mxc`]), else the `lucid-appcontainer` helper ([`appcontainer`]), as the engine
//! picks them (`resolveAgentSandbox` of `desktop/acp_backend.ts`); [`windows`] decides and [`windows_host`] looks at the
//! machine.

pub mod appcontainer;
pub mod bwrap;
pub mod daemon;
pub mod folders;
mod lookup;
pub mod mxc;
pub mod seatbelt;
pub mod win_grants;
mod win_paths;
pub mod windows;
pub mod windows_host;

use std::borrow::Cow;
use std::path::Path;

use lucid_models::engine_discovery::{engine_files_dir, make_engine_files_dir};

use folders::{dirname, join, real_or, real_place, unique};
use lucid_base::exe_path::is_fully_qualified;
use lucid_policy::managed_config::{env_value, managed_config, managed_require_isolation};

pub use lookup::{Located, locate_program};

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
    /// Files the child is kept from reading and writing, such as the token files of engines from before
    /// ADR-R014, by absolute path. bubblewrap puts `/dev/null` over each, Seatbelt denies each name. A relative
    /// path, a path that ends in `/` and anything that exists and is not a regular file are a refusal. The
    /// passthrough hides nothing.
    pub hidden: Vec<String>,
    /// The folder of the engines' token files (ADR-R014), which a contained child is kept from. Set by
    /// [`wrap_for_profile`], which makes the folder first; bubblewrap and Seatbelt cover it.
    pub engine_files: Option<String>,
    /// What is known about omp's daemons. The child is kept from the folders of its backend's list
    /// ([`daemon::Daemons::covered`]): bubblewrap puts an empty folder over each, Seatbelt denies their use. A
    /// folder a variable names outside them, or one of them that is a link to another folder, is a refusal
    /// under both. The passthrough leaves them.
    pub daemons: daemon::Daemons,
    /// The folder of the session's own daemon ([`daemon::Daemons::prepare`], macOS), which the child may use. `None`:
    /// under Seatbelt omp has no daemon and refuses services. Bubblewrap does not read it.
    pub daemon_dir: Option<String>,
    /// The folders and variables a container of Windows is given; the other backends do not read them.
    pub windows: win_grants::WindowsGrants,
}

impl SandboxCtx {
    /// Every folder a container of Windows is given but that of the program.
    pub(crate) fn windows_folders(&self) -> impl Iterator<Item = &str> + Clone {
        let given = &self.windows;
        std::iter::once(&self.workspace)
            .chain(&given.rw)
            .chain(&given.rx)
            .chain(&given.tmp_dir)
            .chain(&self.start_folder)
            .map(String::as_str)
    }
}

/// The variables that say where omp's daemon is, set for every contained child: the folder of its own, else
/// the one in the home folder `home`, which the sandbox hides, and a blank for no TCP address. Neither is
/// empty: omp fills an empty variable from the user's env files.
fn daemon_env(own: Option<String>, home: &str) -> Vec<(String, String)> {
    let dir = own.unwrap_or_else(|| join(&[home, ".omp/run/daemon"]));
    vec![
        ("OMP_DAEMON_DIR".to_owned(), dir),
        ("OMP_DAEMON_TCP".to_owned(), " ".to_owned()),
    ]
}

/// The folders a plan keeps read-only: LUCID's own, the caller's, and the folder of the program a start names
/// when it lies inside the home folder, which is writable. A folder that is the home folder or holds it is left
/// out. "Inside" is by the system's own path parts, not `path_covered`: a mount added here shows a folder, and on
/// Linux and macOS `/home/u\x` is a neighbour of `/home/u`.
pub(crate) fn kept_read_only(argv: &[String], ctx: &SandboxCtx) -> Vec<String> {
    let mut roots = ctx.install_roots.clone();
    roots.extend(ctx.read_only.iter().cloned());
    if let Some(bin) = argv.first().filter(|bin| bin.starts_with('/')) {
        // The home folder by both its names: a link to the program may lead back into it by the real one.
        let homes = [ctx.home.clone(), real_or(&ctx.home)];
        let bin = join(&[bin]);
        for path in [bin.clone(), real_or(&bin)] {
            let folder = dirname(&path);
            let inside = homes.iter().any(|h| Path::new(folder).starts_with(h));
            if inside && !homes.iter().any(|h| Path::new(h).starts_with(folder)) {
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
    /// Windows: the `lucid-appcontainer` helper, at this absolute path.
    AppContainer(String),
    /// Windows: the MXC executor.
    Mxc(mxc::Mxc),
    /// Not contained: the same start, which the caller must disclose.
    Noop,
}

impl Backend {
    /// The name the TypeScript gives it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Bwrap(_) => "bwrap",
            Self::Seatbelt(_) => "seatbelt",
            Self::AppContainer(_) => "appcontainer",
            Self::Mxc(_) => "mxc",
            Self::Noop => "noop",
        }
    }

    /// The list of omp's daemon folders this backend keeps a session from. `None`: it keeps it from none.
    #[must_use]
    pub const fn cover(&self) -> Option<daemon::Cover> {
        match self {
            Self::Bwrap(_) => Some(daemon::Cover::Bwrap),
            Self::Seatbelt(_) => Some(daemon::Cover::Seatbelt),
            // The containers of Windows are given folders one by one, and no daemon's is among them.
            Self::AppContainer(_) | Self::Mxc(_) | Self::Noop => None,
        }
    }

    /// Whether this is a container of Windows.
    pub fn on_windows(&self) -> bool {
        matches!(self, Self::AppContainer(_) | Self::Mxc(_))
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
    /// The passthrough is in use: the caller must print [`Resolved::disclosure`].
    pub disclosed: bool,
    /// The policy requires isolation, so a container that fails later is a refusal too.
    pub required: bool,
    /// Why the containers of Windows are not in use, the reason the user can do most about first. Empty elsewhere.
    pub fallback: Vec<windows::Fallback>,
}

impl Resolved {
    /// The start in `backend`, or without one.
    pub fn new(backend: Backend) -> Self {
        Self {
            disclosed: !backend.isolates(),
            backend,
            required: false,
            fallback: Vec::new(),
        }
    }

    /// The lines that say a start on `platform` is not contained.
    pub fn disclosure(&self, platform: &str) -> Vec<String> {
        self.fallback.first().map_or_else(
            || vec![sandbox_disclosure(platform)],
            windows::passthrough_lines,
        )
    }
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

pub(crate) const REQUIRED: &str = "managed policy requires runtime isolation, but";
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
        "win32" => windows::NO_HELPER,
        other => return format!("{REQUIRED} no sandbox backend exists for {other} yet"),
    };
    format!("{REQUIRED} {why}")
}

/// The program to start and the one passed over for it, `None` when `bin` is nowhere.
///
/// A program that is only where it cannot be trusted is a refusal: it is not started, and a start without it
/// would not be contained.
fn trusted(opts: &ResolveOpts<'_>, bin: &str) -> Result<Option<(String, Option<String>)>, String> {
    match (opts.locate)(bin) {
        Located::At { path, passed_over } if is_fully_qualified(&path, opts.platform) => {
            Ok(Some((path, passed_over)))
        }
        Located::At { path, .. } | Located::Untrusted(path) => {
            let why = if bin == seatbelt::PROGRAM {
                format!("only {} is started", seatbelt::SYSTEM_PATH)
            } else {
                "it is in a relative folder of PATH or its name is not text, or the home folder or the workspace is not an absolute path, or the file or its folder can be written by you, a group or others; for root: root does not own them, or they lie in the home folder or the workspace".to_owned()
            };
            Err(format!(
                "{bin} was found only at {path}, which is not trusted to be started ({why}) - {REFUSING}"
            ))
        }
        Located::Missing => Ok(None),
    }
}

/// Whether the bubblewrap at `bin` builds a sandbox here, and the `true` that was passed over to try it.
fn bwrap_works(opts: &ResolveOpts<'_>, bin: &str) -> Result<(bool, Option<String>), String> {
    let (inner, passed_over) = if let Some(find) = opts.inner_program {
        (find(), None)
    } else {
        let (found, passed_over) = match (opts.locate)(lookup::INNER) {
            Located::At { path, passed_over } if path.starts_with('/') => (Some(path), passed_over),
            Located::At { path, .. } | Located::Untrusted(path) => (None, Some(path)),
            Located::Missing => (None, None),
        };
        let fixed = || {
            ["/usr/bin/true", "/bin/true"]
                .into_iter()
                .find(|p| std::path::Path::new(p).is_file())
                .map(str::to_owned)
        };
        (found.or_else(fixed), passed_over)
    };
    let Some(inner) = inner.filter(|p| p.starts_with('/')) else {
        return Err(format!(
            "bwrap is installed ({bin}) and there is no `true` program to try it with (looked in the absolute folders of PATH, /usr/bin and /bin) - {REFUSING}"
        ));
    };
    let works = opts
        .probe
        .map_or_else(|| bwrap::probe(bin, &inner), |probe| probe(bin));
    Ok((works, passed_over))
}

/// The refusal for a sandbox that does not start while PATH has another program it might have started with.
fn none_passed_over(program: &str, passed_over: Option<String>) -> Result<(), String> {
    passed_over.map_or(Ok(()), |other| {
        Err(format!(
            "the sandbox of {program} does not start here, and PATH also has {other}, which this program does not run - {REFUSING}"
        ))
    })
}

/// The backend for this platform (`resolveBackend`). On Windows it finds none: [`windows_host`] looks there.
///
/// # Errors
/// The reason, when the policy requires isolation and no backend works here. With or without such a policy:
/// when the sandbox program is only where it cannot be trusted, when bubblewrap is there and cannot be tried, and
/// when the sandbox does not start and PATH has another program that is not run.
pub fn resolve_backend(opts: &ResolveOpts<'_>) -> BackendResolution {
    let resolved = |backend| {
        Ok(Resolved {
            required: opts.require_isolation,
            ..Resolved::new(backend)
        })
    };
    let mut installed = false;
    if opts.platform == "linux"
        && let Some((bin, passed_over)) = trusted(opts, bwrap::PROGRAM)?
    {
        let (works, inner_passed_over) = bwrap_works(opts, &bin)?;
        if works {
            return resolved(Backend::Bwrap(bin));
        }
        none_passed_over(&bin, passed_over.or(inner_passed_over))?;
        installed = true;
    }
    if opts.platform == "darwin"
        && let Some((bin, passed_over)) = trusted(opts, seatbelt::PROGRAM)?
    {
        if opts.probe.unwrap_or(&seatbelt::probe)(&bin) {
            return resolved(Backend::Seatbelt(bin));
        }
        none_passed_over(&bin, passed_over)?;
        installed = true;
    }
    if opts.require_isolation {
        return Err(refusal(opts.platform, installed));
    }
    resolved(Backend::Noop)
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

/// The backend of this machine (`liveSandboxResolution` of `harness/launcher/lucid_acp.ts`): this platform, the
/// sandbox program as [`locate_program`] finds it on this process's PATH for the home folder `home` and the
/// workspace `workspace`, the real probe run and the managed policy.
///
/// # Errors
/// As [`resolve_backend`]; on Windows also when a program that would contain is there and not trusted.
pub fn live_resolution(home: &str, workspace: &str) -> BackendResolution {
    if cfg!(windows) {
        return windows_host::resolution(home, workspace);
    }
    let platform = host_platform();
    // Read here, as the system holds it: a PATH that is not text is still a PATH.
    let path = env_value("PATH").unwrap_or_default();
    resolve_backend(&ResolveOpts {
        platform,
        require_isolation: require_isolation(),
        locate: &|bin| locate_program(bin, &path, home, workspace, platform),
        probe: None,
        inner_program: None,
    })
}

/// Whether a start here would be decided as the TypeScript decides it: contained, or not contained and said so. On
/// Windows no container is tried for it, which takes seconds.
///
/// # Errors
/// Why this program would refuse a start here ([`live_resolution`]).
pub fn can_start(home: &str, workspace: &str) -> Result<(), String> {
    let resolution = if cfg!(windows) {
        windows_host::resolution_untried(home, workspace)
    } else {
        live_resolution(home, workspace)
    };
    resolution.map(drop)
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
        /// Not contained: the caller must print [`Resolved::disclosure`].
        disclosed: bool,
    },
    /// Do not start.
    Refuse {
        /// Why.
        reason: String,
    },
}

/// Whether `path` names a regular file, or nothing yet, in the one way a file can be hidden by.
fn hideable(path: &str) -> bool {
    // Absolute by the rules of this system: on Windows an engine's token file is `C:\..`.
    Path::new(path).is_absolute()
        && !path.ends_with('/')
        && match std::fs::metadata(path) {
            Ok(meta) => meta.is_file(),
            // A link that leads nowhere is there and is no file.
            Err(e) => {
                e.kind() == std::io::ErrorKind::NotFound && !std::path::Path::new(path).is_symlink()
            }
        }
}

/// The folder of the engines' token files, which a contained start covers, made when it is not there
/// (ADR-R014). `None`: there is no home folder to hold it.
///
/// `Err` says why nothing starts: the workspace or the start folder is or lies in that folder, or it cannot be
/// made.
fn engine_folder(ctx: &SandboxCtx) -> Result<Option<String>, String> {
    let home = Path::new(&ctx.home);
    // As Node's `join` writes it, which the TypeScript's name of the folder is.
    let folder = join(&[&engine_files_dir(home).to_string_lossy()]);
    let real = real_place(&folder);
    // By its real place: a link in a project may lead there.
    if let Some(path) = std::iter::once(&ctx.workspace)
        .chain(&ctx.start_folder)
        .find(|p| !p.is_empty() && Path::new(&real_place(p)).starts_with(&real))
    {
        return Err(format!(
            "{path} lies in LUCID's engine folder ({folder}), which the sandbox is never given; choose another folder"
        ));
    }
    match make_engine_files_dir(home) {
        Ok(made) => Ok(made.map(|_| folder)),
        Err(e) => Err(format!(
            "{e}; without that folder LUCID's engine files cannot be kept out of the sandbox"
        )),
    }
}

/// The one decision at a start (`wrapForProfile`). It refuses when there is no backend under a policy that
/// requires one, when the profile may not run programs, when the profile has no network and nothing can cut
/// it, when a file to hide cannot be hidden, and when a sandbox cannot keep the folder of the engines' token
/// files from the child.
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
    if let Some(path) = ctx.hidden.iter().find(|p| !hideable(p)) {
        return refuse(&format!(
            "{path} cannot be hidden: only a regular file named by an absolute path without a slash at its end can - refusing to start"
        ));
    }
    if let Some(by) = backend.cover() {
        if let Some(dir) = ctx.daemons.elsewhere(by) {
            return refuse(&format!(
                "OMP_DAEMON_DIR sets omp's daemon folder to {dir}, in the environment or in one of omp's env files. A contained session can be kept from that daemon only in its usual place: remove the setting to start - refusing to start"
            ));
        }
        let folders = ctx.daemons.covered(by);
        if let Some(folder) = folders.iter().find(|f| !daemon::in_its_place(f)) {
            let real = real_place(folder);
            return refuse(&format!(
                "omp's daemon folder {folder} is a link to another folder ({real}), which cannot be hidden in its place: remove the link to start - refusing to start"
            ));
        }
    }
    let mut ctx = Cow::Borrowed(ctx);
    if backend.on_windows() {
        if let Some(reason) = windows::folder_refusal(&ctx, cmd) {
            return refuse(&reason);
        }
    } else if backend.isolates() {
        match engine_folder(&ctx) {
            Ok(folder) => ctx.to_mut().engine_files = folder,
            Err(reason) => return refuse(&reason),
        }
    }
    let plan = match backend {
        Backend::Bwrap(bin) => bwrap::wrap(bin, argv, caps, &ctx),
        Backend::Seatbelt(bin) => seatbelt::wrap(bin, argv, caps, &ctx),
        Backend::AppContainer(helper) => appcontainer::wrap(helper, argv, caps, &ctx),
        Backend::Mxc(executor) => match mxc::wrap(executor, argv, caps, &ctx) {
            Ok(plan) => plan,
            Err(reason) => return refuse(&reason),
        },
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

// The plans of bubblewrap and Seatbelt are compared by POSIX paths, and neither is picked on Windows.
#[cfg(test)]
#[cfg(unix)]
mod differential;

#[cfg(test)]
#[cfg(unix)]
mod differential_selftest;

#[cfg(test)]
#[cfg(unix)]
mod differential_windows;
