// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The console events of a start on Windows, and the job omp runs in.

use std::io;
use std::os::windows::io::BorrowedHandle;
use std::os::windows::process::CommandExt as _;
use std::process::Command;
use std::time::Duration;

use lucid_base::owned_child::{Breakaway, KillJob, SUSPENDED, hold_until_closed};
use tokio::process::Child;
use tokio::runtime::Runtime;
use tokio::signal::windows::{
    CtrlBreak, CtrlC, CtrlClose, CtrlShutdown, ctrl_break, ctrl_c, ctrl_close, ctrl_shutdown,
};

use super::{Caught, Ended, is_program};

/// The console events, watched from [`Watch::new`] on. While they are held none of them ends this program
/// by itself; after a close or a shutdown Windows ends it some seconds later, and the job with it.
#[derive(Debug)]
pub struct Watch {
    int: CtrlC,
    brk: CtrlBreak,
    close: CtrlClose,
    shutdown: CtrlShutdown,
}

impl Watch {
    /// Starts watching on `runtime`.
    ///
    /// # Errors
    /// An event cannot be watched.
    pub fn new(runtime: &Runtime) -> io::Result<Self> {
        let _entered = runtime.enter();
        Ok(Self {
            int: ctrl_c()?,
            brk: ctrl_break()?,
            close: ctrl_close()?,
            shutdown: ctrl_shutdown()?,
        })
    }

    /// An event that has come since [`Watch::new`], if any.
    fn early(&mut self, runtime: &Runtime) -> Option<Caught> {
        runtime.block_on(async {
            tokio::select! {
                biased;
                _ = self.int.recv() => Some(Caught::Int),
                _ = self.brk.recv() => Some(Caught::Int),
                _ = self.close.recv() => Some(Caught::Hup),
                _ = self.shutdown.recv() => Some(Caught::Term),
                () = tokio::time::sleep(Duration::from_millis(1)) => None,
            }
        })
    }

    /// Starts `cmd` unless an event came first and waits for its end, while `runtime` runs what else is on
    /// it. The console gives the child each event itself.
    ///
    /// # Errors
    /// The child could not be started, held in its job or waited for.
    pub fn run(
        &mut self,
        runtime: &Runtime,
        cmd: Command,
        breakaway: Breakaway,
    ) -> io::Result<Ended> {
        if let Some(caught) = self.early(runtime) {
            return Ok(Ended::Before(caught));
        }
        run_unwatched(runtime, cmd, breakaway)
    }
}

/// Starts `cmd` suspended, puts it in a job that ends with this program, then lets it run. A child that
/// cannot be held does not run.
fn start(mut cmd: Command, breakaway: Breakaway) -> io::Result<(Child, KillJob)> {
    if !is_program(cmd.get_program()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not an .exe", cmd.get_program().display()),
        ));
    }
    cmd.creation_flags(SUSPENDED);
    let child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()?;
    let (Some(handle), Some(pid)) = (child.raw_handle(), child.id()) else {
        return Err(io::Error::other("the child has no handle"));
    };
    // SAFETY: the handle is the child's, which is not waited for or dropped while this borrow lives.
    let handle = unsafe { BorrowedHandle::borrow_raw(handle) };
    let job = hold_until_closed(handle, pid, breakaway)?;
    Ok((child, job))
}

/// Starts `cmd` in its job and waits for its end, while `runtime` runs what else is on it. What the child
/// left running ends when this returns, but for what left the job where `breakaway` allows that.
///
/// # Errors
/// As [`Watch::run`].
pub fn run_unwatched(runtime: &Runtime, cmd: Command, breakaway: Breakaway) -> io::Result<Ended> {
    runtime.block_on(async {
        let (mut child, job) = start(cmd, breakaway)?;
        let status = child.wait().await?;
        drop(job);
        Ok(Ended::Code(status.code().unwrap_or(1)))
    })
}
