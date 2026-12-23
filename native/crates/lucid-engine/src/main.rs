// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-engine --port N [--engine-port N] [--owners FILE] [-- PROGRAM ARGS...]`
//!
//! Listens on 127.0.0.1:N and passes every request to the TypeScript engine. With a PROGRAM it starts that
//! engine itself, on `--engine-port` or on a free port of its choice, and keeps it running. Without one it expects an engine
//! that runs already on `--engine-port`.

use std::error::Error;
use std::ffi::OsString;
use std::io::{self, Write as _};
use std::net::Ipv4Addr;
use std::process::ExitCode;

use lucid_engine::engine::{EngineCommand, EngineState, supervise};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// The exit code the app reads as "the port is taken" (`ENGINE_EXIT_PORT_BUSY`, `desktop/engine_boot.ts`).
const EXIT_PORT_BUSY: u8 = 48;
const USAGE: &str =
    "usage: lucid-engine --port N [--engine-port N] [--owners FILE] [-- PROGRAM ARGS...]";

#[derive(Debug)]
struct Args {
    port: u16,
    owners: OwnerTable,
    engine: Engine,
}

#[derive(Debug)]
enum Engine {
    Running(u16),
    Started(EngineCommand),
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Args, Box<dyn Error>> {
    let (mut port, mut engine_port, mut owners) = (None, None, OwnerTable::default());
    let mut command = None;
    while let Some(flag) = args.next() {
        if flag == "--" {
            command = Some((args.next().ok_or(USAGE)?, args.by_ref().collect()));
            break;
        }
        let value = args.next().ok_or(USAGE)?;
        let number = || {
            value
                .to_str()
                .and_then(|v| v.parse::<u16>().ok())
                .filter(|p| *p > 0)
        };
        match flag.to_str() {
            Some("--port") => port = Some(number().ok_or(USAGE)?),
            Some("--engine-port") => engine_port = Some(number().ok_or(USAGE)?),
            Some("--owners") => {
                let read = |e: &dyn Error| format!("the owner table cannot be read: {e}");
                let text = std::fs::read_to_string(&value).map_err(|e| read(&e))?;
                owners = OwnerTable::from_json(&text).map_err(|e| read(&e))?;
            }
            _ => return Err(USAGE.into()),
        }
    }
    let engine = match (command, engine_port) {
        (Some((program, args)), port) => Engine::Started(EngineCommand {
            program,
            args,
            port,
        }),
        (None, Some(port)) => Engine::Running(port),
        (None, None) => return Err(USAGE.into()),
    };
    let port = port.ok_or(USAGE)?;
    Ok(Args {
        port,
        owners,
        engine,
    })
}

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    let (code, error) = match run().await {
        Ok(()) => return ExitCode::SUCCESS,
        Err(e) if is_port_busy(&*e) => (EXIT_PORT_BUSY, e),
        Err(e) => (1, e),
    };
    // Nothing is left to tell it to when stderr is closed.
    let _ = writeln!(io::stderr(), "[front-door] cannot start: {error}");
    ExitCode::from(code)
}

fn is_port_busy(e: &(dyn Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::AddrInUse)
}

async fn run() -> Result<(), Box<dyn Error>> {
    let args = parse(std::env::args_os().skip(1))?;
    // Before the engine starts: without the public port there is nothing to start it for.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, args.port)).await?;
    let stop = stop_signal()?;
    let (state, engine) = watch::channel(EngineState::Down("it has not started yet".to_owned()));
    let door = FrontDoor::new(args.port, engine, args.owners, Limits::default());
    let engine = async {
        match args.engine {
            Engine::Running(port) => {
                state.send_replace(EngineState::at(port));
                stop.await;
            }
            Engine::Started(command) => supervise(command, args.port, state, stop).await,
        }
    };
    tokio::select! {
        () = door.serve(listener) => {}
        () = engine => {}
    }
    Ok(())
}

/// Resolves when the program is told to end.
#[cfg(unix)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let (mut term, mut int) = (
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    );
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    })
}

/// Resolves when the program is told to end.
#[cfg(windows)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}
