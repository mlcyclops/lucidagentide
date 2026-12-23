// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Starting the TypeScript engine on a private port, and starting it again when it ends.

use std::convert::Infallible;
use std::ffi::OsString;
use std::io::{self, Write as _};
use std::net::{Ipv4Addr, SocketAddr};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::watch;
use tokio::time::{Instant, sleep};

use crate::log;

/// Where the TypeScript engine is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineState {
    /// It listens here.
    Up(SocketAddr),
    /// It does not run or is still starting, for this reason. Nothing is sent to its port.
    Down(String),
}

impl EngineState {
    /// An engine on `port` of this machine.
    pub fn at(port: u16) -> Self {
        Self::Up((Ipv4Addr::LOCALHOST, port).into())
    }
}

/// How the TypeScript engine is started.
#[derive(Debug, Clone)]
pub struct EngineCommand {
    /// The program.
    pub program: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// Its private port. `None` lets the engine take a free one (`PORT=0`) and say which.
    pub port: Option<u16>,
}

const FIRST_PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
/// An engine that ran this long had started well; the next pause is the first one again.
const RAN_WELL: Duration = Duration::from_secs(60);
/// How long the engine may take to end when asked, before it is killed.
#[cfg(unix)]
const STOP_WAIT: Duration = Duration::from_secs(5);

/// Runs the engine until `stop` resolves, then ends it. When it ends by itself it is started again, after a pause
/// that doubles from 0.5 s to 10 s. `state` always says where it is, or why it is not there.
pub async fn supervise(
    command: EngineCommand,
    public_port: u16,
    state: watch::Sender<EngineState>,
    stop: impl Future<Output = ()>,
) {
    tokio::pin!(stop);
    let mut pause = FIRST_PAUSE;
    loop {
        let started = Instant::now();
        state.send_replace(EngineState::Down("it is starting".to_owned()));
        let reason = match start(&command, public_port) {
            Ok(mut child) => {
                log(format_args!("the TypeScript engine starts"));
                if let Some(port) = command.port {
                    state.send_replace(EngineState::at(port));
                }
                let output = child.stdout.take();
                tokio::select! {
                    ended = child.wait() => match ended {
                        Ok(status) => format!("it ended with {status}"),
                        Err(e) => {
                            // Two engines on one data folder would write over each other.
                            end(child).await;
                            format!("it could not be watched: {e}")
                        }
                    },
                    never = read_port(output, public_port, &state) => match never {},
                    () = &mut stop => {
                        state.send_replace(EngineState::Down("LUCID is closing".to_owned()));
                        return end(child).await;
                    }
                }
            }
            Err(e) => format!("it could not be started: {e}"),
        };
        if started.elapsed() >= RAN_WELL {
            pause = FIRST_PAUSE;
        }
        let reason = format!("{reason}; it starts again within {} s", pause.as_secs_f32());
        log(format_args!("the TypeScript engine is down: {reason}"));
        state.send_replace(EngineState::Down(reason));
        tokio::select! {
            () = sleep(pause) => {}
            () = &mut stop => return,
        }
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

fn start(command: &EngineCommand, public_port: u16) -> io::Result<Child> {
    let mut child = Command::new(&command.program);
    child
        .args(&command.args)
        .env("PORT", command.port.unwrap_or(0).to_string())
        // The engine gives this port out and accepts it in `Host`, and files its state under it.
        .env("LUCID_PUBLIC_PORT", public_port.to_string())
        // The engine ends when this process does.
        .env("LUCID_MAIN_PID", std::process::id().to_string())
        .stdin(Stdio::null());
    if command.port.is_none() {
        child.stdout(Stdio::piped());
    }
    #[cfg(windows)]
    child.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    child.spawn()
}

/// Passes the engine's output on and takes its port from the first line that names it (`dev.ts`, after the bind).
/// Never returns, so that the end of the output is not taken for the end of the engine.
async fn read_port(
    output: Option<ChildStdout>,
    public_port: u16,
    state: &watch::Sender<EngineState>,
) -> Infallible {
    if let Some(output) = output {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        let mut named = false;
        while matches!(output.read_until(b'\n', &mut line).await, Ok(n) if n > 0) {
            if !named && let Some(port) = private_port(&line, public_port) {
                named = true;
                state.send_replace(EngineState::at(port));
            }
            // Reading goes on when nobody takes the output; a full pipe would stop the engine.
            let _ = io::stdout().write_all(&line);
            line.clear();
        }
    }
    std::future::pending().await
}

/// The port in `[engine] listening on private port N, given out as M`.
fn private_port(line: &[u8], public_port: u16) -> Option<u16> {
    let (port, given) = std::str::from_utf8(line)
        .ok()?
        .trim_end()
        .strip_prefix("[engine] listening on private port ")?
        .split_once(", given out as ")?;
    (given.parse() == Ok(public_port)).then(|| port.parse().ok())?
}

/// Asks the engine to end, so that it can stop its own child programs, and kills it when it does not.
async fn end(mut child: Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // std sends no other signal than SIGKILL. The child is not reaped yet, so the pid is still its own.
        let asked = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .await;
        if asked.is_ok_and(|s| s.success())
            && tokio::time::timeout(STOP_WAIT, child.wait()).await.is_ok()
        {
            return;
        }
    }
    if let Err(e) = child.kill().await {
        log(format_args!(
            "the TypeScript engine could not be stopped: {e}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_comes_from_the_engines_own_line_only() {
        for (line, port) in [
            (
                "[engine] listening on private port 41000, given out as 5319\n",
                Some(41000),
            ),
            (
                "[engine] listening on private port 41000, given out as 5319\r\n",
                Some(41000),
            ),
            (
                "[engine] listening on private port 41000, given out as 5320\n",
                None,
            ),
            (
                "x [engine] listening on private port 41000, given out as 5319\n",
                None,
            ),
            (
                "[engine] listening on private port 70000, given out as 5319\n",
                None,
            ),
            ("\n", None),
        ] {
            assert_eq!(private_port(line.as_bytes(), 5319), port, "{line}");
        }
    }
}
