// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The runs on this machine: the real scanner, sandbox, proxy, signals and omp.

use std::cell::RefCell;
use std::io::{self, Write};
use std::process::Command;
use std::time::Duration;

use lucid_base::child::run_held;
use lucid_base::open_files::give_back;
use tokio::runtime::Runtime;

use super::{Attachment, Engine, Host, Launch, SESSION, run_argv};
use crate::attach::{PREFIX, attach_here};
use crate::egress::{self, AuditFile};
use crate::policy::{EngineKind, cli_master_session};
use crate::preflight::resolve_scanner_env;
use crate::repo::{Env, process_env, repo_root};
use crate::sandbox::windows::runtime_verdict;
use crate::sandbox::{live_resolution, mxc, windows_host};
use crate::scanner_probe::{PROBE_TIMEOUT, probe_scanner};
use crate::signals::{Ended, Watch, run_unwatched};

/// What stays alive while omp runs.
struct Machine {
    runtime: Runtime,
    home: String,
    cwd: String,
    watch: RefCell<Option<Watch>>,
    /// The audit file of the proxy, until the proxy is started with it.
    audit: RefCell<Option<AuditFile>>,
}

impl Machine {
    fn new() -> io::Result<Self> {
        Ok(Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
            home: std::env::home_dir()
                .map(|h| h.to_string_lossy().into_owned())
                .unwrap_or_default(),
            cwd: std::env::current_dir()?.to_string_lossy().into_owned(),
            watch: RefCell::new(None),
            audit: RefCell::new(None),
        })
    }

    fn spawn(&self, launch: &Launch) -> io::Result<Ended> {
        let cmd = command(launch);
        // The request of a Windows container holds the session's variables: it is not left on the disk.
        mxc::release_later(&launch.args);
        let ended = match self.watch.borrow_mut().as_mut() {
            Some(watch) => watch.run(&self.runtime, cmd, launch.breakaway),
            None => run_unwatched(&self.runtime, cmd, launch.breakaway),
        };
        mxc::release(&launch.args);
        ended
    }
}

fn command(launch: &Launch) -> Command {
    let mut cmd = Command::new(&launch.cmd);
    cmd.args(&launch.args)
        .current_dir(&launch.cwd)
        .env_clear()
        .envs(&launch.env);
    give_back(&mut cmd);
    cmd
}

/// Whether the agent of `launch`, which asks for its version, answers from inside its container of Windows.
///
/// # Errors
/// What was seen instead.
pub fn boots_here(launch: &Launch) -> Result<(), String> {
    runtime_verdict(run_held(command(launch), Duration::from_secs(60), 1 << 20))
}

/// A line of the attach as the session writes it: the attach starts its lines as the TypeScript launcher
/// does, and the session's lines start with `[lucid]` (ADR-R012 point 10).
fn own_prefix(line: &str) -> String {
    match line.strip_prefix(PREFIX) {
        Some(rest) => format!("[{SESSION}]{rest}"),
        None => line.to_owned(),
    }
}

/// The engine attach of this machine: a running engine of any data folder, else a headless one started
/// from `repo`. What the session loads follows from what the engine can do.
///
/// # Errors
/// As [`attach_here`], the line with the session's start.
fn attach<'a>(env: &Env, home: &str, repo: &str, err: &mut dyn Write) -> Attachment<'a> {
    let found = attach_here(env, home, repo, &mut |line| {
        let _ = err.write_all(own_prefix(line).as_bytes());
    });
    let Some(mut attached) = found.map_err(|why| own_prefix(&why))? else {
        return Ok(None);
    };
    let can = attached.capabilities;
    let kind = EngineKind {
        window: can.window,
        creator: can.creator,
        code_graph: can.code_graph,
    };
    let notices = attached.notices.iter().chain(&attached.secret_notice);
    Ok(Some(Engine {
        env: attached.env.clone(),
        session: cli_master_session(kind).session,
        notices: notices.map(|line| own_prefix(line)).collect(),
        detach: Box::new(move || attached.detach()),
    }))
}

/// The session, `acp` or `--mode rpc` that `argv` asks for ([`run_argv`]), with the environment of this
/// process and the real machine behind [`Host`]. Returns the exit code.
pub fn start_here(argv: &[String], err: &mut dyn Write) -> i32 {
    let machine = match Machine::new() {
        Ok(machine) => machine,
        Err(e) => {
            let _ = writeln!(err, "lucid: {e}");
            return 1;
        }
    };
    let env = process_env();
    let repo = match repo_root() {
        Ok(repo) => repo,
        Err(why) => {
            let _ = writeln!(err, "lucid: {why}.");
            return 1;
        }
    };
    *machine.audit.borrow_mut() = Some(AuditFile::live(&env, &machine.home));
    let host = Host {
        repo,
        home: &machine.home,
        cwd: &machine.cwd,
        data_root: None,
        probe: &|env| {
            resolve_scanner_env(env, repo, &machine.home)?;
            probe_scanner(env, repo, PROBE_TIMEOUT)
        },
        attach: &|env, err| attach(env, &machine.home, repo, err),
        // Signals that cannot be watched keep what the system does with them.
        watch: &|| *machine.watch.borrow_mut() = Watch::new(&machine.runtime).ok(),
        sandbox: &|workspace| live_resolution(&machine.home, workspace),
        proxy: &|| {
            let file = machine.audit.borrow_mut().take()?;
            egress::start(&machine.runtime, file)
        },
        grants: &windows_host::grants,
        boots: &boots_here,
        spawn: &|launch| machine.spawn(launch),
    };
    let code = run_argv(argv, env, &host, err);
    egress::stop(&machine.runtime);
    code
}
