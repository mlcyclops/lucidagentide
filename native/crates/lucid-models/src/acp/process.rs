// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent as this process's child: start, read, watch for exit, stop.

use std::fs::File;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::{AcpClient, AcpSpawn, ContainedSpawn, Inner, Stop, locked, pipe};

/// Bounds for a stop: Windows `taskkill`'s own run, then the child's exit.
#[cfg(windows)]
const TASKKILL: Duration = Duration::from_secs(10);
const STOP_EXIT: Duration = Duration::from_secs(5);
/// How long after an exit its last output may still arrive.
const DRAIN: Duration = Duration::from_secs(1);
/// How often the watcher looks for an exit its pipes did not announce.
const EXIT_POLL: Duration = Duration::from_millis(50);

impl AcpClient {
    /// Start the agent as a child. A failure to start is not returned: it ends the connection, so
    /// every request fails with the reason and `on_exit` is called.
    pub fn start(&self) {
        // A stopped or ended client stays ended; a child started now would answer nobody.
        if self.is_dead() {
            return;
        }
        let spawn = locked(&self.inner.spawn).clone();
        let header = format!(
            "\n[acp spawn {} cmd={} cwd={}]\n",
            now_iso(),
            spawn.cmd,
            spawn.cwd.display()
        );
        self.inner.log(header.as_bytes());
        if let Err(error) = self.try_start(&spawn) {
            self.inner.die(
                &format!("acp: agent process failed to start: {error}"),
                None,
            );
        }
    }

    fn try_start(&self, spawn: &AcpSpawn) -> std::io::Result<()> {
        let mut command = Command::new(&spawn.cmd);
        command
            .args(&spawn.args)
            .current_dir(&spawn.cwd)
            .envs(spawn.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        if spawn.windows_hide {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn()?;
        let ends = take_pipes(&mut child);
        *locked(&self.inner.child) = Some(child);
        let (stdin, stdout, stderr) = ends?;

        let (writer, queue) = mpsc::channel();
        self.inner.state().writer = Some(writer);
        let inner = Arc::clone(&self.inner);
        thread::spawn(move || write_loop(&inner, stdin, &queue));

        let (done, drained) = mpsc::channel();
        let inner = Arc::clone(&self.inner);
        let finished = done.clone();
        thread::spawn(move || read_loop(&inner, stdout, &finished));
        let inner = Arc::clone(&self.inner);
        thread::spawn(move || {
            pipe::pump(
                stderr,
                || inner.is_dead(),
                |chunk| {
                    inner.stderr(chunk);
                    true
                },
            );
            let _ = done.send(());
        });
        let inner = Arc::clone(&self.inner);
        thread::spawn(move || watch(&inner, &drained));
        Ok(())
    }

    /// Start what `contain` makes of this client's spawn (a lane put in the sandbox). A contained
    /// spawn stays console-less.
    ///
    /// # Errors
    /// Whatever `contain` fails with; nothing is started then.
    pub fn start_contained<E>(
        &self,
        contain: impl FnOnce(&AcpSpawn) -> Result<ContainedSpawn, E>,
    ) -> Result<(), E> {
        let asked = locked(&self.inner.spawn).clone();
        let contained = contain(&asked)?;
        {
            let mut spawn = locked(&self.inner.spawn);
            spawn.windows_hide |= contained.cmd != spawn.cmd;
            spawn.cmd = contained.cmd;
            spawn.args = contained.args;
            spawn.env = contained.env;
        }
        self.release_after_start(contained.release);
        self.start();
        Ok(())
    }

    /// End the agent and fail everything waiting. True only once the end is CONFIRMED; false when
    /// part of it may still run, so a caller must not start a replacement in the same workspace.
    /// Idempotent; a failed attempt is retried while the child still runs. Blocks for the bounds
    /// of the kill. Called from `on_exit` during a stop it answers false: nothing is confirmed
    /// yet.
    ///
    /// # Panics
    /// Never in practice: only if a thread panicked while holding the stop lock.
    pub fn stop(&self) -> bool {
        let me = thread::current().id();
        let mut state = locked(&self.inner.stopping);
        loop {
            match *state {
                Stop::Done(outcome) => return outcome,
                Stop::Running(by) if by == me => return false,
                Stop::Running(_) => {
                    state = self.inner.stop_done.wait(state).expect("acp lock poisoned");
                }
                Stop::Idle => break,
            }
        }
        *state = Stop::Running(me);
        drop(state);
        let outcome = self.end_tree();
        *locked(&self.inner.stopping) = if outcome || !self.inner.running() {
            Stop::Done(outcome)
        } else {
            Stop::Idle
        };
        self.inner.stop_done.notify_all();
        outcome
    }

    fn fail_waiting(&self) {
        self.inner.die("acp: agent connection stopped", None);
    }

    fn end_tree(&self) -> bool {
        // The holder owns the agent's tree and ends it whole.
        let held = self.inner.state().held.clone();
        if let Some(io) = held {
            self.fail_waiting();
            return io.kill();
        }
        self.inner.kill_child(|| self.fail_waiting())
    }
}

type Pipes = (File, File, File);

fn take_pipes(child: &mut Child) -> std::io::Result<Pipes> {
    let missing = || std::io::Error::other("a child pipe is missing");
    Ok((
        pipe::pipe_file(child.stdin.take().ok_or_else(missing)?)?,
        pipe::pipe_file(child.stdout.take().ok_or_else(missing)?)?,
        pipe::pipe_file(child.stderr.take().ok_or_else(missing)?)?,
    ))
}

pub(super) fn now_iso() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

fn write_loop(inner: &Inner, mut stdin: File, queue: &Receiver<Vec<u8>>) {
    // Ends when the client drops its sender (the agent died) or the pipe breaks (the exit follows).
    while let Ok(line) = queue.recv() {
        if !pipe::write_all(&mut stdin, &line, || inner.is_dead()) {
            return;
        }
        inner.queued.fetch_sub(line.len(), Ordering::SeqCst);
    }
}

/// Ends the connection if a handler panics, so no request waits on a reader that is gone.
struct ReaderGuard<'a>(&'a Inner);

impl Drop for ReaderGuard<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.die("acp: a message handler panicked", None);
        }
    }
}

fn read_loop(inner: &Arc<Inner>, stdout: File, done: &Sender<()>) {
    let _guard = ReaderGuard(inner);
    let mut lines = pipe::Lines::default();
    pipe::pump(
        stdout,
        || inner.is_dead(),
        |chunk| {
            inner.started();
            lines.push(chunk);
            loop {
                match lines.next() {
                    Ok(Some(line)) => inner.handle(&line),
                    Ok(None) => return true,
                    Err(pipe::TooLong) => {
                        inner.kill_child(|| {
                            inner.die("acp: the agent sent a message over 64 MiB", None);
                        });
                        return false;
                    }
                }
            }
        },
    );
    let _ = done.send(());
}

/// Settle the connection once the child has exited and its last output was read.
fn watch(inner: &Inner, drained: &Receiver<()>) {
    let mut open = 2;
    let status = loop {
        match inner.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                inner.die(
                    &format!("acp: lost track of the agent process: {error}"),
                    None,
                );
                return;
            }
        }
        if open == 0 {
            thread::sleep(EXIT_POLL);
        } else if drained.recv_timeout(EXIT_POLL) != Err(RecvTimeoutError::Timeout) {
            open -= 1;
        }
    };
    let deadline = Instant::now() + DRAIN;
    while open > 0
        && drained
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
    {
        open -= 1;
    }
    let code = status.code();
    inner.exited(code, &code.map_or_else(|| "null".into(), |c| c.to_string()));
}

impl Inner {
    fn try_wait(&self) -> std::io::Result<Option<ExitStatus>> {
        match locked(&self.child).as_mut() {
            Some(child) => child.try_wait(),
            None => Ok(None),
        }
    }

    /// Whether the child exists and has not exited.
    fn running(&self) -> bool {
        locked(&self.child)
            .as_mut()
            .is_some_and(|c| !matches!(c.try_wait(), Ok(Some(_))))
    }

    /// True once the child has exited, false if it still runs after `within`.
    fn gone_within(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        loop {
            if !self.running() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// `omp` is the agent process itself: SIGTERM, then SIGKILL if it has not exited in time.
    /// `release` runs once the first signal is out, so no replacement starts before it.
    #[cfg(unix)]
    pub(super) fn kill_child(&self, release: impl FnOnce()) -> bool {
        {
            let mut child = locked(&self.child);
            // Unreaped while we hold the lock, so the pid is still ours.
            if let Some(child) = child.as_mut()
                && matches!(child.try_wait(), Ok(None))
            {
                let mut term = Command::new("/bin/sh");
                term.args(["-c", "kill -TERM \"$1\"", "sh", &child.id().to_string()]);
                // A signal that could not be sent is covered by the SIGKILL below.
                let _ = crate::proc::run_bounded(&mut term, STOP_EXIT);
            }
        }
        release();
        if self.gone_within(STOP_EXIT) {
            return true;
        }
        if let Some(child) = locked(&self.child).as_mut() {
            let _ = child.kill();
        }
        self.gone_within(STOP_EXIT)
    }

    /// On Windows `omp.exe` is a shim over a `bun.exe` grandchild with the agent's tools under it,
    /// so the whole tree goes (ADR-0385). Confirmed means `taskkill` ended every process and the
    /// child's exit was seen. `taskkill` is named by its System32 path.
    #[cfg(windows)]
    pub(super) fn kill_child(&self, release: impl FnOnce()) -> bool {
        release();
        if !self.running() {
            return true;
        }
        let Some(pid) = locked(&self.child).as_ref().map(Child::id) else {
            return true;
        };
        let env: std::collections::HashMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        let mut taskkill = Command::new(lucid_base::exe_path::system32_exe("taskkill.exe", &env));
        taskkill.args(["/PID", &pid.to_string(), "/T", "/F"]);
        std::os::windows::process::CommandExt::creation_flags(&mut taskkill, 0x0800_0000);
        let tree_ended =
            crate::proc::run_bounded(&mut taskkill, TASKKILL).is_some_and(|c| c.success);
        if !tree_ended && let Some(child) = locked(&self.child).as_mut() {
            let _ = child.kill();
        }
        let exited = self.gone_within(STOP_EXIT);
        tree_ended && exited
    }
}
