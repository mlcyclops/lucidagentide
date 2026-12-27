// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-engine-rs --port N [--owners FILE] --engine-folder DIR -- PROGRAM ARGS...`
//!
//! Listens on 127.0.0.1:N, starts the TypeScript engine PROGRAM on a socket file, keeps it running and passes every
//! request on to it. DIR is where the engine is installed and becomes its process folder. PROGRAM has to be the engine
//! itself: a program that starts the engine in turn would not be recognized at the other end of the socket.
//!
//! `lucid-engine-rs --port N --attach M` passes requests on to an engine on port M that somebody else started.
//!
//! `--owners FILE` names a JSON object from group to owner (`{"usage": "rust"}`) that counts before the table this
//! program was built with. With `LUCID_ENGINE_COMPARE=1` this
//! program answers the reads of the groups the TypeScript engine owns as well and logs where the two differ.

use std::collections::HashMap;
use std::error::Error;
use std::ffi::OsString;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use lucid_engine::compare::Compare;
use lucid_engine::engine::{
    Engine, EngineCommand, EngineState, HandOver, MAIN_TOKEN, SETTINGS_TOKEN, VAULT_TOKEN,
    supervise,
};
use lucid_engine::link::SocketFolder;
use lucid_engine::log::{self, log};
use lucid_engine::old_engine::{LastEngine, data_folder};
use lucid_engine::owners::OwnerTable;
use lucid_engine::parent;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::usage::{Config, Usage};
use lucid_engine::voice::{self, Voice};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// The exit code the app reads as "the port is taken" (`ENGINE_EXIT_PORT_BUSY`, `desktop/engine_boot.ts`).
const EXIT_PORT_BUSY: u8 = 48;
const USAGE: &str = "usage: lucid-engine-rs --port N ([--owners FILE] --engine-folder DIR -- PROGRAM ARGS... | --attach PORT), \
                     DIR and a PROGRAM with a folder in it as full paths; FILE a full path";
/// Set to `1`: compare the groups of the TypeScript engine with this program's answers.
const COMPARE: &str = "LUCID_ENGINE_COMPARE";

#[derive(Debug)]
enum Target {
    Attach(u16),
    Start(EngineCommand),
}

/// The command line.
#[derive(Debug)]
struct Args {
    port: u16,
    owners: Option<PathBuf>,
    target: Target,
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Option<Args> {
    let (mut port, mut folder, mut attach, mut program, mut owners) =
        (None, None, None, None, None);
    let number = |v: &OsString| v.to_str()?.parse::<u16>().ok().filter(|p| *p > 0);
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.to_str()? {
            "--port" => port = Some(number(&value)?),
            "--attach" => attach = Some(number(&value)?),
            "--owners" => owners = Some(PathBuf::from(value)),
            "--engine-folder" => folder = Some(PathBuf::from(value)),
            "--" => {
                program = Some(value);
                break;
            }
            _ => return None,
        }
    }
    let target = match (attach, folder, program) {
        (Some(port), None, None) if owners.is_none() => Target::Attach(port),
        (None, Some(folder), Some(program)) => {
            // A relative path would mean one thing here and another in the engine's folder.
            let path = Path::new(&program);
            if !folder.is_absolute()
                || !(path.is_absolute() || path.components().count() == 1)
                || owners.as_ref().is_some_and(|o| !o.is_absolute())
            {
                return None;
            }
            Target::Start(EngineCommand {
                program,
                args: args.collect(),
                folder,
            })
        }
        _ => return None,
    };
    Some(Args {
        port: port?,
        owners,
        target,
    })
}

/// The table this program was built with and the owners in `file`. A file that is named and cannot be used stops the
/// program: nobody may guess who writes a file.
fn owner_table(file: Option<&Path>) -> Result<OwnerTable, String> {
    let table = OwnerTable::embedded();
    let Some(file) = file else {
        return Ok(table);
    };
    let place = file.display();
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("the owners in {place} cannot be read: {e}"))?;
    table
        .with_owners(&text)
        .map_err(|e| format!("the owners in {place} cannot be used: {e}"))
}

fn main() -> ExitCode {
    let limits = limits();
    let served = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(Box::from)
        .and_then(|runtime| {
            let served = runtime.block_on(serve(limits));
            // Without waiting: on Windows a thread may still read output of the engine that a program it started holds
            // open.
            runtime.shutdown_background();
            served
        });
    let code = match served {
        Ok(()) => 0,
        Err(e) => {
            log(format_args!("cannot start: {e}"));
            if is_port_busy(&*e) { EXIT_PORT_BUSY } else { 1 }
        }
    };
    log::finish();
    ExitCode::from(code)
}

/// The limits this process can keep, with its limit on open files raised to what they need.
#[cfg(unix)]
fn limits() -> Limits {
    use rustix::process::{Resource, getrlimit, setrlimit};

    let need = Limits::default().files();
    let mut files = getrlimit(Resource::Nofile);
    // `None` is no limit.
    if files.current.is_some_and(|n| n < need) {
        let before = files.current;
        files.current = Some(files.maximum.map_or(need, |most| most.min(need)));
        if setrlimit(Resource::Nofile, files).is_err() {
            files.current = before;
        }
    }
    files
        .current
        .map_or_else(Limits::default, Limits::for_files)
}

/// The limits this process can keep. Windows sets none on open files.
#[cfg(windows)]
fn limits() -> Limits {
    Limits::default()
}

fn is_port_busy(e: &(dyn Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::AddrInUse)
}

async fn serve(limits: Limits) -> Result<(), Box<dyn Error>> {
    let Args {
        port,
        owners,
        target,
    } = parse(std::env::args_os().skip(1)).ok_or(USAGE)?;
    let owners = owner_table(owners.as_deref())?;
    // Before the engine starts: without the public port there is nothing to start it for.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let told = stop_signal()?;
    let stop = async {
        tokio::select! {
            () = told => {}
            () = parent::ended(parent::from_env()) => {}
        }
    };
    // Known before the first request comes.
    let begin = match &target {
        Target::Attach(engine) => {
            EngineState::Up(Engine::attached((Ipv4Addr::LOCALHOST, *engine).into()))
        }
        Target::Start(_) => EngineState::Down("it is starting".to_owned()),
    };
    let (state, engine) = watch::channel(begin);
    let door = FrontDoor::new(port, engine, owners, limits);
    match target {
        // It does not know that engine's token, so it answers nothing itself.
        Target::Attach(_) => {
            tokio::spawn(door.serve(listener));
            stop.await;
        }
        Target::Start(command) => {
            let folder = data_folder().ok_or("there is no home folder")?;
            let nonce = nonce()?;
            let main_token = match token(MAIN_TOKEN)? {
                Some(given) => given,
                // As an engine does that is given none.
                None => random_hex::<32>()?,
            };
            let home = std::env::home_dir().ok_or("there is no home folder")?;
            let group = Config::new(
                home,
                command.folder.clone(),
                environment(),
                main_token.clone(),
            );
            let voice = Arc::new(Voice::new(voice::Config::new(
                group.home.clone(),
                &command.folder,
                group.env.clone(),
                main_token.clone(),
            )));
            // The server it started ends with this program, whichever way that returns.
            let _whisper = StopWhisper(Arc::clone(&voice));
            let mut door = door
                .with_usage(Arc::new(Usage::new(group.clone())))
                .with_voice(voice);
            if std::env::var_os(COMPARE).is_some_and(|v| v == "1") {
                let report = Box::new(|line: String| log(format_args!("{line}")));
                match Compare::new(group, folder.join("engine-compare"), report) {
                    Ok(compare) => door = door.with_compare(Arc::new(compare)),
                    Err(e) => log(format_args!("nothing is compared: {e}")),
                }
            }
            // A task of its own: nothing the supervisor does may hold up a request.
            tokio::spawn(door.serve(listener));
            let old = LastEngine::new(&folder, port, &nonce);
            let what = HandOver {
                public_port: port,
                nonce,
                main_token,
                vault_token: token(VAULT_TOKEN)?,
                settings_token: token(SETTINGS_TOKEN)?,
            };
            let sockets = SocketFolder::new(&folder)?;
            supervise(command, what, sockets, old, state, stop).await;
        }
    }
    Ok(())
}

/// Ends the whisper-server of the group `voice` when dropped.
struct StopWhisper(Arc<Voice>);

impl Drop for StopWhisper {
    fn drop(&mut self) {
        self.0.stop_whisper();
    }
}

/// The environment as text; a variable that is none is of no use to the group.
fn environment() -> HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// The nonce the app gave this program, which it expects from the engine too, or a new one.
fn nonce() -> Result<String, Box<dyn Error>> {
    if let Some(given) = std::env::var_os("LUCID_ENGINE_NONCE").filter(|n| !n.is_empty()) {
        return Ok(given
            .into_string()
            .map_err(|_| "LUCID_ENGINE_NONCE is not text")?);
    }
    Ok(random_hex::<16>()?)
}

fn random_hex<const N: usize>() -> io::Result<String> {
    use std::fmt::Write as _;
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

/// The token in this variable, in the form an engine takes (`isToken`, `desktop/engine_handoff.ts`).
fn token(name: &str) -> Result<Option<String>, String> {
    let Some(given) = std::env::var_os(name).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let fits =
        |t: &String| (32..=512).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic());
    let given = given.into_string().ok().filter(fits);
    given
        .map(Some)
        .ok_or_else(|| format!("{name} is not a token"))
}

/// Resolves when the program is told to end.
#[cfg(unix)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    // The terminal it was started in has closed.
    let mut hup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
            _ = hup.recv() => {}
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
