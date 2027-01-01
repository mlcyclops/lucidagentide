// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The runs that start omp: the session in a terminal, `acp` and `--mode rpc` (`runTui`, `runAcp`, `runRpc`
//! and `execGated` of `harness/launcher/lucid_acp.ts`).
//!
//! Each one checks first and starts omp last: the check before a start, the omp to run, then for the
//! session the refusal of an extension option, LUCID's settings files, the welcome, whether a person is
//! there and the engine; then omp's arguments, the sandbox and the start with this program's terminal.
//! Whatever fails on the way refuses with one line on stderr and omp is not started. What the session says
//! about its engine is held until the start is decided, so a refused start says none of it.
//!
//! What touches the machine comes in through [`Host`], so the order and every refusal are tested without
//! a scanner, a sandbox or an omp.

use std::io::{self, Write};
use std::path::Path;

use lucid_base::owned_child::Breakaway;

use crate::argv::{
    AcpArgv, SessionArgv, UNATTENDED_ENV, attended, build_acp_args, build_rpc_args,
    build_session_args, engine_wanted, foreign_extension_flag, foreign_extension_refusal,
    settings_end_uncertain,
};
use crate::cli::home_refusal;
use crate::data_root::discovery_files;
use crate::omp_launch::{Session, omp_entry_of, omp_head_length, omp_session_launch};
use crate::policy::MASTER_ENGINE_ENV;
use crate::preflight::preflight;
use crate::repo::{Env, assets, launcher_bun, resolve_omp};
use crate::sandbox::folders::{install_folders, real_or};
use crate::sandbox::{
    Backend, BackendResolution, ProfileCaps, REQUIRED, SandboxCtx, SandboxDecision, SandboxPlan,
    SandboxProxy,
    daemon::{Cover, Daemons, in_its_place},
    host_platform, mxc,
    win_grants::WindowsGrants,
    windows::too_long,
    windows_host::GrantsAsk,
    wrap_for_profile,
};
use crate::session_args::{SessionKind, SessionRefusal, on_disk};
use crate::signals::Ended;
use crate::start_folder::{is_js_space, lucid_start, resolve};

mod live;
#[cfg(test)]
mod refusals;

pub use live::{boots_here, start_here};

/// What the user reads when there is no omp, without the program's prefix.
pub const NO_OMP: &str = "omp is not installed (LUCID looked at LUCID_OMP_BIN, the bundled copy, ~/.bun/bin and the folders on PATH). Install it with: bun add -g @oh-my-pi/pi-coding-agent\n";

/// The prefix of the session's lines on stderr.
pub const SESSION: &str = "lucid";
/// The prefix of the lines of `lucid acp`.
pub const ACP: &str = "lucid acp";
/// The prefix of the lines of `lucid --mode rpc`.
pub const RPC: &str = "lucid rpc";

/// One start of a program: omp, or the sandbox around it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "what a start is made of")]
pub struct Launch {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// The folder it starts in: LUCID's start folder, never the project.
    pub cwd: String,
    /// Its whole environment.
    pub env: Env,
    /// Whether what it starts may outlive `lucid`: only without a sandbox, where omp's daemon is the user's own.
    pub breakaway: Breakaway,
}

/// A session's place at an engine.
#[expect(
    missing_debug_implementations,
    reason = "holds a closure, which has no Debug"
)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct Engine<'a> {
    /// The variables the engine hands the session.
    pub env: Env,
    /// What the session loads ([`crate::policy::cli_master_session`]).
    pub session: SessionKind,
    /// Lines for the user about what this engine cannot do, each with its prefix and line end.
    pub notices: Vec<String>,
    /// Leaves the engine. Called once, after omp ended or when it is not started.
    pub detach: Box<dyn FnMut() + 'a>,
}

/// What an attach gives: the engine, none, or the line of a session that does not start.
pub type Attachment<'a> = Result<Option<Engine<'a>>, String>;

/// What a run asks of the machine. A test hands in its own.
#[expect(
    missing_debug_implementations,
    reason = "holds closures, which have no Debug"
)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct Host<'a> {
    /// The repo root.
    pub repo: &'a str,
    /// The user's home folder.
    pub home: &'a str,
    /// The folder the user is in.
    pub cwd: &'a str,
    /// The data root the start folder is made in. `None`: the one the environment names.
    pub data_root: Option<&'a str>,
    /// Asks the scanner once. It may name the scanner in the environment, which omp then gets.
    pub probe: &'a dyn Fn(&mut Env) -> Result<(), String>,
    /// Attaches to an engine. `Ok(None)` after one line on the writer when it cannot; `Err` is the line of a
    /// session that does not start. What it writes reaches stderr once the start is decided.
    pub attach: &'a dyn Fn(&Env, &mut dyn Write) -> Attachment<'a>,
    /// Starts watching the signals: called once the checks passed, before anything is started.
    pub watch: &'a dyn Fn(),
    /// The sandbox of this machine for a start in the workspace named, an absolute path.
    pub sandbox: &'a dyn Fn(&str) -> BackendResolution,
    /// Starts the egress proxy. `None`: it cannot be started.
    pub proxy: &'a dyn Fn() -> Option<SandboxProxy>,
    /// The folders and variables of a session in a container of Windows, or why there can be none.
    pub grants: &'a dyn Fn(&GrantsAsk<'_>) -> Result<WindowsGrants, String>,
    /// Whether the agent answers `--version` inside its container of Windows, or what was seen instead.
    pub boots: &'a dyn Fn(&Launch) -> Result<(), String>,
    /// Starts the program with this program's terminal and waits for its end.
    pub spawn: &'a dyn Fn(&Launch) -> io::Result<Ended>,
}

fn say(err: &mut dyn Write, text: &str) {
    // A closed stderr does not change what happens.
    let _ = err.write_all(text.as_bytes());
}

/// The two lines of a failed check before a start. `joint` is what follows `refusing to start`: the
/// session and `acp` have a dash there, `--mode rpc` a colon.
fn gate_refusal(label: &str, reason: &str, joint: &str) -> String {
    format!(
        "[{label}] FAIL-CLOSED: {reason}\n[{label}] refusing to start{joint} the Lucid security gate must be loaded (never an ungated agent).\n"
    )
}

const DASH: &str = " \u{2014}";
const COLON: &str = ":";

fn fail_closed(err: &mut dyn Write, label: &str, refusal: &SessionRefusal) -> i32 {
    say(err, &format!("[{label}] FAIL-CLOSED: {refusal}\n"));
    i32::from(refusal.exit_code())
}

/// The check before a start and the omp to run, or the exit code after the refusal was said. A home folder
/// that is not absolute refuses before anything is looked up in it.
fn checked(
    label: &str,
    joint: &str,
    env: &mut Env,
    host: &Host<'_>,
    err: &mut dyn Write,
) -> Result<String, i32> {
    if let Some(why) = home_refusal(host.home) {
        say(err, &format!("[{label}] FAIL-CLOSED: {why}\n"));
        return Err(1);
    }
    if let Err(reason) = preflight(&assets(host.repo).gate, || (host.probe)(env)) {
        say(err, &gate_refusal(label, &reason, joint));
        return Err(1);
    }
    resolve_omp(env, host.repo, host.home).ok_or_else(|| {
        say(err, &format!("[{label}] {NO_OMP}"));
        1
    })
}

/// The folder the agent works in: `LUCID_WORKSPACE`, else the folder the user is in.
fn workspace(env: &Env, host: &Host<'_>) -> String {
    env.get("LUCID_WORKSPACE")
        .map_or_else(|| host.cwd.to_owned(), Clone::clone)
}

/// Whether `lucid acp` was asked for omp's isolation overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "asked or not")]
pub enum Isolate {
    /// Not asked.
    No,
    /// `--isolate`.
    Yes,
}

/// The folders of the programs the next start trusts: where each of `programs` lies, by its name and by
/// its real path, and `sidecar`. The sandbox makes them read-only, so a session cannot put another
/// program in their place. Taken are only those inside the home folder or the workspace, by name and by
/// real path, which the session may write and sees already: naming any other folder would show it to the
/// session. One that is not absolute, that is not there, or that is the home folder or holds it, is left out.
/// "Inside" and "holds" are by the system's own path parts, not `path_covered`, which takes `\` for `/`: a
/// mount added here shows a folder, and on Linux and macOS `/home/u\x` is a neighbour of `/home/u`.
pub fn trusted_folders(
    programs: &[&str],
    sidecar: Option<&str>,
    home: &str,
    workspace: &str,
) -> Vec<String> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let parent = |p: &Path| p.parent().map(Path::to_path_buf);
    let mut folders = Vec::new();
    for program in programs.iter().map(Path::new) {
        folders.extend(parent(program));
        folders.extend(real(program).as_deref().and_then(parent));
    }
    for dir in sidecar.iter().map(Path::new) {
        folders.push(dir.to_path_buf());
        folders.extend(real(dir));
    }
    let named = [home, workspace];
    let resolved = named.map(real_or);
    let inside = |path: &str| {
        let path = Path::new(path);
        named.iter().any(|root| path.starts_with(root))
            || resolved.iter().any(|root| path.starts_with(root))
    };
    let shown = |folder: &str| {
        let real = real_or(folder);
        inside(&resolve("/", &[folder]))
            && resolved
                .iter()
                .any(|root| Path::new(&real).starts_with(root))
    };
    let mut out: Vec<String> = Vec::new();
    for folder in folders {
        let text = folder.to_string_lossy().into_owned();
        let usable =
            folder.is_absolute() && folder.is_dir() && !Path::new(home).starts_with(&folder);
        if usable && shown(&text) && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// What [`exec_gated`] starts.
struct Gated<'a> {
    label: &'a str,
    omp: &'a str,
    /// omp's arguments.
    args: &'a [String],
    /// The folder the agent works in, as given.
    cwd: &'a str,
    env: &'a Env,
    /// The lines about the session's engine, said when the start is not refused.
    engine_lines: &'a [u8],
}

/// The folders of the programs this start trusted, for the sandbox to keep read-only: those of omp, of
/// the script omp is when it runs on Bun (`entry`), of Bun, of the scanner's Python and of its sidecar.
fn trusted(
    g: &Gated<'_>,
    host: &Host<'_>,
    workspace: &str,
    bun: Option<&str>,
    entry: Option<&str>,
) -> Vec<String> {
    let var = |name: &str| g.env.get(name).map(String::as_str);
    let programs: Vec<&str> = [Some(g.omp), entry, bun, var("SCANNER_PYTHON")]
        .into_iter()
        .flatten()
        .collect();
    trusted_folders(&programs, var("LUCID_SCANNER_DIR"), host.home, workspace)
}

/// The folder of the session's own omp daemon, after what a contained start needs on disk was made. When
/// macOS gives none, omp's background services are off in the session, and one line says so.
///
/// # Errors
/// The line of the refusal: with bubblewrap, a folder in the home folder that the plan binds, for a folder of
/// its list to be mounted below it, cannot be made.
fn daemon_dir(
    g: &Gated<'_>,
    home: &str,
    daemons: &Daemons,
    resolution: &BackendResolution,
    err: &mut dyn Write,
) -> Result<Option<String>, String> {
    let Some(by) = resolution.as_ref().ok().and_then(|r| r.backend.cover()) else {
        return Ok(None);
    };
    let dir = daemons.prepare(by);
    let label = g.label;
    match by {
        Cover::Bwrap => {
            let unmade = daemons.covered(by).into_iter().find(|f| {
                Path::new(f).starts_with(home)
                    && in_its_place(f)
                    && Path::new(f).parent().is_some_and(|up| !up.exists())
            });
            if let Some(up) = unmade.as_deref().and_then(|f| Path::new(f).parent()) {
                let up = up.display();
                return Err(format!(
                    "[{label}] omp's folder {up} cannot be made, and a contained session needs it - refusing to start\n"
                ));
            }
        }
        Cover::Seatbelt if dir.is_none() => say(
            err,
            &format!(
                "[{label}] omp's background services are off in this session: their folder in ~/.omp/run/contained cannot be made.\n"
            ),
        ),
        Cover::Seatbelt => {}
    }
    Ok(dir)
}

/// `plan` started in the start folder `cwd` with the start's variables `env`.
fn launch_of(plan: SandboxPlan, cwd: &str, env: &Env, breakaway: Breakaway) -> Launch {
    let mut env = env.clone();
    env.extend(plan.env);
    Launch {
        cmd: plan.cmd,
        args: plan.args,
        cwd: cwd.to_owned(),
        env,
        breakaway,
    }
}

/// Whether the agent of `argv` starts in its container of Windows, planned as `plan`. `launch` makes a start of a plan.
fn starts_inside(
    argv: &[String],
    plan: &SandboxPlan,
    decide: &dyn Fn(&[String]) -> SandboxDecision,
    launch: &dyn Fn(SandboxPlan) -> Launch,
    boots: &dyn Fn(&Launch) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(why) = too_long(&plan.cmd, &plan.args) {
        return Err(why);
    }
    let mut asked = argv[..omp_head_length(argv)].to_vec();
    asked.push("--version".to_owned());
    match decide(&asked) {
        SandboxDecision::Spawn { plan, .. } => {
            let launch = launch(plan);
            let answer = boots(&launch);
            mxc::release(&launch.args);
            answer
        }
        SandboxDecision::Refuse { reason } => Err(reason),
    }
}

/// The sandbox's decision on `argv`. A container of Windows can work here for `cmd.exe` and not for the agent, which
/// reads far more, so there the agent is tried first (`wrapAgentLaunch` of `desktop/acp_backend.ts`). When it does not
/// start, nothing does: a session could spoil the next one's start, so only the user turns the sandbox off.
/// `boots` is [`Host::boots`].
pub fn decide(
    argv: &[String],
    ctx: &SandboxCtx,
    resolution: &mut BackendResolution,
    launch: &dyn Fn(SandboxPlan) -> Launch,
    boots: &dyn Fn(&Launch) -> Result<(), String>,
) -> SandboxDecision {
    let by = |resolution: &BackendResolution, argv: &[String]| {
        wrap_for_profile(argv, ProfileCaps::TRUSTED_LOCAL, ctx, resolution)
    };
    let decision = by(resolution, argv);
    let (Ok(r), SandboxDecision::Spawn { plan, .. }) = (&*resolution, &decision) else {
        return decision;
    };
    let kind = match r.backend {
        Backend::Mxc(_) => "MXC container",
        Backend::AppContainer(_) => "AppContainer",
        _ => return decision,
    };
    let Err(why) = starts_inside(argv, plan, &|asked| by(resolution, asked), launch, boots) else {
        return decision;
    };
    mxc::release(&plan.args);
    let detail = format!("the agent could not start inside the {kind}: {why}");
    if r.required {
        *resolution = Err(format!("{REQUIRED} {detail}"));
        return by(resolution, argv);
    }
    SandboxDecision::Refuse {
        reason: format!(
            "{detail}. The sandbox itself works on this computer, so the session does not start without it. To start without a sandbox, turn the Windows sandbox off in the Security panel"
        ),
    }
}

/// What to start for `g`, after the lines the user reads about the sandbox and the engine were said
/// (`execGated` up to the spawn): the proxy when the sandbox contains and the session may use the network,
/// LUCID's start folder, the launch on LUCID's Bun, omp's daemon folders, then the sandbox's decision.
///
/// # Errors
/// The lines of the refusal.
fn plan_start(g: &Gated<'_>, host: &Host<'_>, err: &mut dyn Write) -> Result<Launch, String> {
    let label = g.label;
    let workspace = resolve(host.cwd, &[g.cwd]);
    let mut resolution = (host.sandbox)(&workspace);
    let contained = resolution.as_ref().is_ok_and(|r| r.backend.isolates());
    let mut proxy = None;
    if contained && ProfileCaps::TRUSTED_LOCAL.can_network {
        proxy = (host.proxy)();
        if proxy.is_none() {
            say(err, &format!("[{label}] {}\n", crate::egress::NETWORK_OFF));
        }
    }
    let home = host.home;
    let bun = launcher_bun(g.env, host.repo).ok();
    let bun = bun.as_deref();
    let start = lucid_start(g.env, host.data_root).map_err(|e| format!("[{label}] {e}\n"))?;
    let session = Session {
        bin: g.omp,
        bun,
        repo: host.repo,
        start: &start.cwd,
        workspace: g.cwd,
        cwd: host.cwd,
        env: g.env,
    };
    let argv = omp_session_launch(&session, g.args).map_err(|e| format!("[{label}] {e}\n"))?;
    let read_only = trusted(g, host, &workspace, bun, omp_entry_of(&argv));
    let lucid_bun = g.env.get("LUCID_BUN_BIN").map(String::as_str);
    // The files that hold an engine's token. Listed here, after the attach, so the file of an engine that
    // was just started is among them.
    let hidden = discovery_files(g.env, home)
        .into_iter()
        .map(|file| file.to_string_lossy().into_owned())
        .collect();
    let daemons = Daemons::find(g.env, home);
    let daemon_dir = daemon_dir(g, home, &daemons, &resolution, err)?;
    let windows = resolution.as_ref().is_ok_and(|r| r.backend.on_windows());
    let grants = if windows {
        let asked = GrantsAsk {
            repo: host.repo,
            home,
            workspace: &workspace,
            bun,
            omp: omp_entry_of(&argv).or_else(|| argv.first().map(String::as_str)),
            env: &start.env,
        };
        (host.grants)(&asked)
            .map_err(|why| format!("[{label}] FAIL-CLOSED: {why}\n[{label}] refusing to start\n"))?
    } else {
        WindowsGrants::default()
    };
    let ctx = SandboxCtx {
        workspace,
        start_folder: Some(start.cwd.clone()),
        home: home.to_owned(),
        proxy,
        install_roots: install_folders(host.repo, lucid_bun, None, g.env, home),
        read_only,
        hidden,
        engine_files: None,
        daemons,
        daemon_dir,
        windows: grants,
    };
    // `decide` makes no uncontained start of a contained one, so this holds for what it answers too.
    let breakaway = if contained {
        Breakaway::Forbidden
    } else {
        Breakaway::Allowed
    };
    let launch = |plan| launch_of(plan, &start.cwd, &start.env, breakaway);
    let decision = decide(&argv, &ctx, &mut resolution, &launch, host.boots);
    let not_contained = |reason: &str| {
        // The policy line is for a resolution that is itself a refusal; any other reason speaks for itself.
        let policy = if resolution.is_err() {
            format!("{DASH} exec must be runtime-isolated under this org's policy (ADR-0157).")
        } else {
            String::new()
        };
        format!("[{label}] FAIL-CLOSED: {reason}\n[{label}] refusing to start{policy}\n")
    };
    let plan = match decision {
        SandboxDecision::Spawn { plan, .. } => plan,
        SandboxDecision::Refuse { reason } => return Err(not_contained(&reason)),
    };
    // Nothing refuses from here on.
    let _ = err.write_all(g.engine_lines);
    if let Ok(r) = resolution.as_ref()
        && r.disclosed
    {
        for line in r.disclosure(host_platform()) {
            say(err, &format!("[{label}] {line}\n"));
        }
    }
    Ok(launch(plan))
}

/// Starts omp in the sandbox and returns its exit code (`execGated`): 1 when something refuses, 127 when
/// the program does not start.
fn exec_gated(g: &Gated<'_>, host: &Host<'_>, err: &mut dyn Write) -> i32 {
    (host.watch)();
    let launch = match plan_start(g, host, err) {
        Ok(launch) => launch,
        Err(refusal) => {
            say(err, &refusal);
            return 1;
        }
    };
    match (host.spawn)(&launch) {
        Ok(Ended::Code(code)) => code,
        Ok(Ended::Before(signal)) => signal.exit_code(),
        Err(e) => {
            let label = g.label;
            say(err, &format!("[{label}] failed to launch omp: {e}\n"));
            127
        }
    }
}

/// Whether LUCID's welcome takes the place of omp's: yes unless `LUCID_WELCOME` is `off`, `0` or `false`.
fn welcome(env: &Env) -> bool {
    let value = env.get("LUCID_WELCOME").map_or("", String::as_str);
    let value = value.trim_matches(is_js_space);
    !["off", "0", "false"]
        .iter()
        .any(|w| value.eq_ignore_ascii_case(w))
}

/// The session in a terminal with the user's arguments `passthru` (`runTui`). Returns the exit code:
/// omp's, 1 for a refusal, 2 for an extension option, 127 when omp does not start.
pub fn run_session(passthru: &[String], mut env: Env, host: &Host<'_>, err: &mut dyn Write) -> i32 {
    let a = assets(host.repo);
    let omp = match checked(SESSION, DASH, &mut env, host, err) {
        Ok(omp) => omp,
        Err(code) => return code,
    };
    if let Some(flag) = foreign_extension_flag(passthru) {
        let line = foreign_extension_refusal(flag);
        say(err, &format!("[{SESSION}] {line}\n"));
        return 2;
    }
    // The prompt cache settings are not optional: a checkout without them is broken.
    for file in [&a.cache_config, &a.browser_approval] {
        if !on_disk(file) {
            say(
                err,
                &format!(
                    "[{SESSION}] missing {file}; refusing to start without LUCID's settings overlays.\n"
                ),
            );
            return 1;
        }
    }
    let welcome = welcome(&env);
    let (attended, rest) = attended(&env, passthru);
    let (wanted, rest) = engine_wanted(&env, &rest);
    let build = |engine: Option<&SessionKind>| {
        let asked = SessionArgv {
            repo: host.repo,
            welcome,
            passthru: &rest,
            engine,
        };
        build_session_args(&asked, &on_disk)
    };
    // A refusal the arguments decide by themselves asks no engine.
    if settings_end_uncertain(&rest)
        && let Err(refusal) = build(None)
    {
        return fail_closed(err, SESSION, &refusal);
    }
    // Only after the check before a start passed. What is said about the engine waits for the start.
    let mut engine_lines = Vec::new();
    let attached = if wanted && !crate::attach::engine_off(&env) {
        (host.attach)(&env, &mut engine_lines)
    } else {
        Ok(None)
    };
    // Before anything of the start exists: nothing is left to take down.
    let mut engine = match attached {
        Ok(engine) => engine,
        Err(why) => {
            say(err, &format!("{why}\n"));
            return 1;
        }
    };
    for notice in engine.iter().flat_map(|e| &e.notices) {
        engine_lines.extend_from_slice(notice.as_bytes());
    }
    let args = match build(engine.as_ref().map(|e| &e.session)) {
        Ok(args) => args,
        Err(refusal) => {
            if let Some(e) = engine.as_mut() {
                (e.detach)();
            }
            return fail_closed(err, SESSION, &refusal);
        }
    };
    let cwd = workspace(&env, host);
    if let Some(e) = &engine {
        // A `lucid` started from an agent's shell inherits that session's engine addresses. This session
        // has its own from the engine; one it was not given stays absent. A reply holds only names of
        // `attach::REPLY_NAMES` and `attach::OLDER_REPLY_NAMES`, none of which this program sets or reads for
        // the start.
        env.retain(|name, _| !MASTER_ENGINE_ENV.contains(&name.as_str()));
        env.extend(e.env.clone());
    }
    // Unattended unless asked: the web gate inside omp then refuses what would wait for a person.
    let unattended = if attended { "0" } else { "1" };
    env.insert(UNATTENDED_ENV.to_owned(), unattended.to_owned());
    let gated = Gated {
        label: SESSION,
        omp: &omp,
        args: &args,
        cwd: &cwd,
        env: &env,
        engine_lines: &engine_lines,
    };
    let code = exec_gated(&gated, host, err);
    if let Some(e) = engine.as_mut() {
        (e.detach)();
    }
    code
}

/// `lucid acp [--isolate]` (`runAcp`): the gated omp as an ACP agent for an editor, on this program's
/// standard streams. Returns the exit code: omp's, 1 for a refusal, 127 when omp does not start.
pub fn run_acp(isolate: Isolate, mut env: Env, host: &Host<'_>, err: &mut dyn Write) -> i32 {
    let isolate = isolate == Isolate::Yes;
    let a = assets(host.repo);
    let omp = match checked(ACP, DASH, &mut env, host, err) {
        Ok(omp) => omp,
        Err(code) => return code,
    };
    // An isolation that was asked for and cannot be had refuses; it never runs without.
    if isolate && !on_disk(&a.acp_config) {
        let file = &a.acp_config;
        say(
            err,
            &format!("[{ACP}] FAIL-CLOSED: --isolate needs {file}, which is missing\n"),
        );
        return 1;
    }
    let asked = AcpArgv {
        repo: host.repo,
        isolate,
    };
    let args = match build_acp_args(&asked, &on_disk) {
        Ok(args) => args,
        Err(refusal) => return fail_closed(err, ACP, &refusal),
    };
    let cwd = workspace(&env, host);
    let gated = Gated {
        label: ACP,
        omp: &omp,
        args: &args,
        cwd: &cwd,
        env: &env,
        engine_lines: &[],
    };
    exec_gated(&gated, host, err)
}

/// `lucid --mode rpc [..]` (`runRpc`): the gated session the browser panel's host starts, with the whole
/// argv as `passthru`. It works in the folder it is started in. Returns the exit code as [`run_acp`].
pub fn run_rpc(passthru: &[String], mut env: Env, host: &Host<'_>, err: &mut dyn Write) -> i32 {
    let omp = match checked(RPC, COLON, &mut env, host, err) {
        Ok(omp) => omp,
        Err(code) => return code,
    };
    let args = match build_rpc_args(host.repo, passthru, &on_disk) {
        Ok(args) => args,
        Err(refusal) => return fail_closed(err, RPC, &refusal),
    };
    let gated = Gated {
        label: RPC,
        omp: &omp,
        args: &args,
        cwd: host.cwd,
        env: &env,
        engine_lines: &[],
    };
    exec_gated(&gated, host, err)
}

/// What `lucid tui` writes to stderr before it starts, the same bytes as the TypeScript launcher's.
const OLD_WORD_NOTICE: &str = "lucid: the word \"tui\" is going away; run lucid without it.\n";

/// The run `argv` asks for, one of the three: `acp [--isolate]`, `--mode rpc ..` with the whole argv
/// handed on, else the session, whose own word (`session`, or the older one) is not omp's. The older word
/// writes a one-line notice to `err` first.
pub fn run_argv(argv: &[String], env: Env, host: &Host<'_>, err: &mut dyn Write) -> i32 {
    let word = |i: usize| argv.get(i).map(String::as_str);
    match word(0) {
        Some("acp") if argv[1..].iter().any(|a| a == "--isolate") => {
            run_acp(Isolate::Yes, env, host, err)
        }
        Some("acp") => run_acp(Isolate::No, env, host, err),
        Some("--mode") if word(1) == Some("rpc") => run_rpc(argv, env, host, err),
        Some("session") => run_session(&argv[1..], env, host, err),
        Some(crate::cli::OLD_SESSION) => {
            // A closed pipe does not stop the session.
            let _ = err.write_all(OLD_WORD_NOTICE.as_bytes());
            run_session(&argv[1..], env, host, err)
        }
        _ => run_session(argv, env, host, err),
    }
}

// Their omp, paths and sandbox are those of Linux and macOS.
#[cfg(test)]
#[cfg(unix)]
mod tests;
