// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The runs on this machine: the real scanner, sandbox, proxy, signals and omp.

use std::cell::RefCell;
use std::io::{self, Write};
use std::process::Command;
use std::sync::Arc;

use tokio::runtime::Runtime;

use lucid_base::exe_path::{is_executable, program_path};

use super::{Engine, Host, Isolate, Launch, run_acp, run_rpc, run_session};
use crate::egress::{self, AuditSink, Mediated};
use crate::preflight::resolve_scanner_env;
use crate::repo::{Env, process_env, repo_root};
use crate::sandbox::{host_platform, live_resolution};
use crate::scanner_probe::{PROBE_TIMEOUT, probe_scanner};
use crate::signals::{Ended, Watch, run_unwatched};

/// What stays alive while omp runs.
struct Machine {
    runtime: Runtime,
    home: String,
    cwd: String,
    watch: RefCell<Option<Watch>>,
    proxy: RefCell<Option<Mediated>>,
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
            proxy: RefCell::new(None),
        })
    }

    fn spawn(&self, launch: &Launch) -> io::Result<Ended> {
        let mut cmd = Command::new(&launch.cmd);
        cmd.args(&launch.args)
            .current_dir(&launch.cwd)
            .env_clear()
            .envs(&launch.env);
        match self.watch.borrow_mut().as_mut() {
            Some(watch) => watch.run(&self.runtime, cmd),
            None => run_unwatched(&self.runtime, cmd),
        }
    }
}

/// The engine attach of this machine.
fn attach<'a>(_env: &Env, err: &mut dyn Write) -> Option<Engine<'a>> {
    // The attach is its own slice; until it is merged every session starts without an engine.
    let _ = err.write_all(
        b"[lucid] engine unavailable (this build cannot attach yet); starting without engine-backed tools\n",
    );
    None
}

/// Runs `run` with the environment of this process and the real machine behind [`Host`].
fn here(err: &mut dyn Write, run: impl FnOnce(Env, &Host<'_>, &mut dyn Write) -> i32) -> i32 {
    let machine = match Machine::new() {
        Ok(machine) => machine,
        Err(e) => {
            let _ = writeln!(err, "lucid: {e}");
            return 1;
        }
    };
    let env = process_env();
    let repo = repo_root();
    let sink = Arc::new(AuditSink::live(&env, &machine.home));
    let host = Host {
        repo,
        home: &machine.home,
        cwd: &machine.cwd,
        data_root: None,
        probe: &|env| {
            resolve_scanner_env(env, repo, &machine.home);
            probe_scanner(env, repo, PROBE_TIMEOUT)
        },
        attach: &attach,
        // Signals that cannot be watched keep what the system does with them.
        watch: &|| *machine.watch.borrow_mut() = Watch::new(&machine.runtime).ok(),
        sandbox: &live_resolution,
        program: &|name, env| program_path(name, env, host_platform(), is_executable),
        proxy: &|| {
            let mediated = egress::start(&machine.runtime, Arc::clone(&sink))?;
            let sandbox = mediated.sandbox.clone();
            *machine.proxy.borrow_mut() = Some(mediated);
            Some(sandbox)
        },
        spawn: &|launch| machine.spawn(launch),
    };
    run(env, &host, err)
}

/// The session in a terminal on this machine ([`run_session`]).
pub fn session_here(passthru: &[String], err: &mut dyn Write) -> i32 {
    here(err, |env, host, err| run_session(passthru, env, host, err))
}

/// `lucid acp` on this machine ([`run_acp`]).
pub fn acp_here(isolate: Isolate, err: &mut dyn Write) -> i32 {
    here(err, |env, host, err| run_acp(isolate, env, host, err))
}

/// `lucid --mode rpc` on this machine ([`run_rpc`]).
pub fn rpc_here(passthru: &[String], err: &mut dyn Write) -> i32 {
    here(err, |env, host, err| run_rpc(passthru, env, host, err))
}
