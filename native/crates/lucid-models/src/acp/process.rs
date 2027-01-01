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

use super::{AcpClient, AcpSpawn, Agent, ContainedSpawn, Ended, Inner, Stop, locked, pipe};

/// Bounds for a stop: Windows `taskkill`'s own run, then the child's exit.
#[cfg(windows)]
const TASKKILL: Duration = Duration::from_secs(10);
const STOP_EXIT: Duration = Duration::from_secs(5);
/// How long after an exit its last output may still arrive.
const DRAIN: Duration = Duration::from_secs(1);
/// How often the watcher looks for an exit its pipes did not announce.
const EXIT_POLL: Duration = Duration::from_millis(50);

impl Inner {
    /// The child and its pipes; None when this client ended or has its agent already.
    fn spawn_child(&self, spawn: &AcpSpawn) -> std::io::Result<Option<Pipes>> {
        let mut command = Command::new(&spawn.cmd);
        if !spawn.inherit_env {
            command.env_clear();
        }
        command
            .args(&spawn.args)
            .current_dir(&spawn.cwd)
            .envs(spawn.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut slot = locked(&self.child);
        {
            // A child started now would answer nobody, or orphan the agent that runs.
            let mut state = self.state();
            if state.dead.is_some() || state.agent != Agent::None {
                return Ok(None);
            }
            state.agent = Agent::Taken;
        }
        let header = format!(
            "\n[acp spawn {} cmd={} cwd={}]\n",
            now_iso(),
            spawn.cmd,
            spawn.cwd.display()
        );
        self.log(header.as_bytes());
        #[cfg(unix)]
        let child = lucid_base::open_files::give_back(&mut command).spawn()?;
        #[cfg(windows)]
        let child = {
            use lucid_base::owned_child::{NO_WINDOW, spawn_in_job};
            let flags = if spawn.windows_hide { NO_WINDOW } else { 0 };
            let (child, job) = spawn_in_job(&mut command, flags)?;
            *locked(&self.job) = job;
            child
        };
        take_pipes(slot.insert(child)).map(Some)
    }
}

impl AcpClient {
    /// Start the agent as a child. A failure to start is not returned: it ends the connection, so
    /// every request fails with the reason and `on_exit` is called. A client that ended, or that
    /// already has its agent, starts nothing.
    pub fn start(&self) {
        let spawn = locked(&self.inner.spawn).clone();
        if let Err(error) = self.try_start(spawn) {
            self.inner.die(
                &format!("acp: agent process failed to start: {error}"),
                None,
            );
        }
    }

    fn try_start(&self, spawn: AcpSpawn) -> std::io::Result<()> {
        let inner = Arc::clone(&self.inner);
        let (done, drained) = mpsc::channel();
        let (tell, told) = mpsc::channel();
        // The thread that starts the child stays until its end: on Linux a program may ask to be
        // killed when its parent goes, and there the parent is this thread (`PR_SET_PDEATHSIG`,
        // bubblewrap's `--die-with-parent`).
        thread::Builder::new().spawn(move || {
            let ends = inner.spawn_child(&spawn);
            let runs = matches!(ends, Ok(Some(_)));
            // The caller waits for it.
            let _ = tell.send(ends);
            if runs {
                watch(&inner, &drained);
            }
        })?;
        let gone = |_| std::io::Error::other("the thread that starts it ended");
        let Some((stdin, stdout, stderr)) = told.recv().map_err(gone)?? else {
            return Ok(());
        };

        let (writer, queue) = mpsc::channel();
        let (alive, ended) = pipe::life()?;
        let ended_too = ended.clone();
        {
            // Ended meanwhile: without a writer the child's stdin closes.
            let mut state = self.inner.state();
            if state.dead.is_none() {
                state.writer = Some(writer);
                state.alive = Some(alive);
            }
        }
        let inner = Arc::clone(&self.inner);
        thread::spawn(move || write_loop(&inner, stdin, &queue));

        let inner = Arc::clone(&self.inner);
        let finished = done.clone();
        thread::spawn(move || read_loop(&inner, stdout, &ended, &finished));
        let inner = Arc::clone(&self.inner);
        thread::spawn(move || {
            pipe::pump(
                stderr,
                &ended_too,
                || inner.is_dead(),
                |chunk| {
                    inner.stderr(chunk);
                    true
                },
            );
            let _ = done.send(());
        });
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

    /// End the agent and fail everything waiting. True only once the end is CONFIRMED, for every
    /// agent this client was handed; false when part of one may still run or be about to, so a
    /// caller must not start a replacement in the same workspace. May be called again: what is not
    /// confirmed is tried again, what is stays true. Blocks for the bounds of the kill. Called
    /// from `on_exit` during a stop it answers false: nothing is confirmed yet. `on_exit` runs
    /// once the first signal is out, so a replacement it starts comes after it.
    ///
    /// # Panics
    /// Never in practice: only if a thread panicked while holding the stop lock.
    pub fn stop(&self) -> bool {
        let me = thread::current().id();
        let mut state = locked(&self.inner.stopping);
        while let Stop::Running(by) = *state {
            if by == me {
                return false;
            }
            state = self.inner.stop_done.wait(state).expect("acp lock poisoned");
        }
        *state = Stop::Running(me);
        drop(state);
        let _attempt = StopAttempt(&self.inner);
        self.end_agents()
    }

    fn end_agents(&self) -> bool {
        let (links, ended) = {
            let mut state = self.inner.state();
            state.stopped = true;
            let ended = state.end("acp: agent connection stopped");
            (state.unended.clone(), ended)
        };
        // A holder owns its agent's tree and ends it whole.
        for io in &links {
            io.send_kill();
        }
        // Without a child this only tells.
        let child_ended = self.inner.kill_child(ended);
        for io in &links {
            self.inner.confirm_end(io);
        }
        let state = self.inner.state();
        child_ended && state.unended.is_empty() && state.agent != Agent::Launching
    }
}

/// Hands the stop on when it is over, also when a handler panicked in it: the next call then tries
/// again instead of waiting for ever.
struct StopAttempt<'a>(&'a Inner);

impl Drop for StopAttempt<'_> {
    fn drop(&mut self) {
        *locked(&self.0.stopping) = Stop::Idle;
        self.0.stop_done.notify_all();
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
pub(super) struct HandlerGuard<'a>(pub(super) &'a Inner);

impl Drop for HandlerGuard<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.die("acp: a message handler panicked", None);
        }
    }
}

fn read_loop(inner: &Arc<Inner>, stdout: File, ended: &pipe::Ended, done: &Sender<()>) {
    let _guard = HandlerGuard(inner);
    let mut lines = pipe::Lines::default();
    pipe::pump(
        stdout,
        ended,
        || inner.is_dead(),
        |chunk| {
            inner.started();
            lines.push(chunk);
            loop {
                match lines.next() {
                    Ok(Some(line)) => inner.handle(&line),
                    Ok(None) => return true,
                    Err(pipe::TooLong) => {
                        inner.abandon("acp: the agent sent a message over 64 MiB");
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
    #[cfg(unix)]
    inner.sleep_until_exit();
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

/// Another signal than SIGTERM ended it. The sandbox's own program gives the signal of what it ran as 128 and more.
#[cfg(unix)]
fn ended_otherwise(status: ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    let signal = status.signal().or_else(|| Some(status.code()? - 128));
    signal.is_some_and(|signal| signal > 0 && signal != rustix::process::Signal::TERM.as_raw())
}

impl Inner {
    fn try_wait(&self) -> std::io::Result<Option<ExitStatus>> {
        match locked(&self.child).as_mut() {
            Some(child) => child.try_wait(),
            None => Ok(None),
        }
    }

    /// Without taking the exit from whoever asks for it next. When the system cannot do that, the
    /// caller looks again and again.
    #[cfg(unix)]
    fn sleep_until_exit(&self) {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
        let pid = locked(&self.child).as_ref().map(Child::id);
        let pid = pid.and_then(|id| Pid::from_raw(i32::try_from(id).ok()?));
        let left = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
        while let Some(pid) = pid
            && waitid(WaitId::Pid(pid), left).is_err_and(|e| e == rustix::io::Errno::INTR)
        {}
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
    /// `ended` is told once the first signal is out, so no replacement starts before it.
    #[cfg(unix)]
    pub(super) fn kill_child(&self, ended: Option<Ended>) -> bool {
        {
            let mut child = locked(&self.child);
            // Unreaped while we hold the lock, so the pid is still ours.
            let status = child.as_mut().map(Child::try_wait);
            if matches!(status, Some(Ok(Some(_)))) {
                let _ = self.ended_before.set(true);
            }
            if let Some(child) = child.as_mut()
                && matches!(status, Some(Ok(None)))
            {
                let mut term = Command::new("/bin/sh");
                term.args(["-c", "kill -TERM \"$1\"", "sh", &child.id().to_string()]);
                // A signal that could not be sent is covered by the SIGKILL below.
                let _ = crate::proc::run_bounded(&mut term, STOP_EXIT);
            }
        }
        self.tell(ended, None);
        let gone = self.gone_within(STOP_EXIT);
        let status = gone.then(|| self.try_wait().ok().flatten()).flatten();
        let _ = self.ended_before.set(status.is_some_and(ended_otherwise));
        if gone {
            return true;
        }
        if let Some(child) = locked(&self.child).as_mut() {
            let _ = child.kill();
        }
        self.gone_within(STOP_EXIT)
    }

    /// On Windows `omp.exe` is a shim over a `bun.exe` grandchild with the agent's tools under it,
    /// so the whole tree goes (ADR-0385). Confirmed means the child's exit was seen, and `taskkill`
    /// ended every process or none is left in the job: it reports a failure also when a process was
    /// gone before its turn came, as the agent is that its container's helper takes along. `taskkill` is named by its System32 path. `ended` is told once it
    /// runs, so no replacement starts before it.
    #[cfg(windows)]
    pub(super) fn kill_child(&self, ended: Option<Ended>) -> bool {
        // The pid stays ours while the handle is open, even after an exit.
        let pid = locked(&self.child)
            .as_mut()
            .and_then(|c| (!matches!(c.try_wait(), Ok(Some(_)))).then(|| c.id()));
        let _ = self.ended_before.set(pid.is_none());
        let Some(pid) = pid else {
            self.tell(ended, None);
            if self.tree_left.load(Ordering::SeqCst) && self.job_empty_within(STOP_EXIT) {
                self.tree_left.store(false, Ordering::SeqCst);
            }
            return !self.tree_left.load(Ordering::SeqCst);
        };
        let env: std::collections::HashMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        let mut taskkill = Command::new(lucid_base::exe_path::system32_exe("taskkill.exe", &env));
        taskkill.args(["/PID", &pid.to_string(), "/T", "/F"]);
        std::os::windows::process::CommandExt::creation_flags(&mut taskkill, 0x0800_0000);
        // Until it is known to have worked, also when `on_exit` panics below.
        self.tree_left.store(true, Ordering::SeqCst);
        let taskkill = crate::proc::Tool::start(&mut taskkill, TASKKILL);
        self.tell(ended, None);
        let mut tree_ended = taskkill
            .and_then(crate::proc::Tool::finish)
            .is_some_and(|c| c.success);
        if !tree_ended {
            if let Some(child) = locked(&self.child).as_mut() {
                let _ = child.kill();
            }
            tree_ended = self.job_empty_within(STOP_EXIT);
        }
        self.tree_left.store(!tree_ended, Ordering::SeqCst);
        let exited = self.gone_within(STOP_EXIT);
        tree_ended && exited
    }

    /// Whether nothing of the child's tree is left, seen in its job. False when there is none to ask.
    #[cfg(windows)]
    fn job_empty_within(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        loop {
            let left = locked(&self.job)
                .as_ref()
                .and_then(lucid_base::owned_child::Job::pids);
            if left.as_ref().is_some_and(Vec::is_empty) {
                return true;
            }
            if left.is_none() || Instant::now() >= deadline {
                self.log(
                    format!("\n[acp stop: what the agent started is not seen to end: {left:?}]\n")
                        .as_bytes(),
                );
                return false;
            }
            thread::sleep(EXIT_POLL);
        }
    }
}
