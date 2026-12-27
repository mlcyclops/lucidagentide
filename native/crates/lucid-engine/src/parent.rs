// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ending with the program that started this one, by the engine's own rule (`desktop/parent_watch.ts`):
//! `LUCID_MAIN_PID` names it, and only a definite "no such process" counts as its end. Unlike the engine this program does
//! not ask again and again: the system tells it, so it sleeps while there is nothing to do.

use std::collections::HashMap;
use std::time::Duration;

#[cfg(unix)]
use std::os::fd::OwnedFd;

use lucid_base::parent_watch::{ParentWatch, parent_alive, parent_watch_config};

/// The parent to watch, from `LUCID_MAIN_PID` and `LUCID_PARENT_WATCH_MS`. `None` when nobody claims to be it.
pub fn from_env() -> Option<ParentWatch> {
    let env: HashMap<_, _> = ["LUCID_MAIN_PID", "LUCID_PARENT_WATCH_MS"]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
        .collect();
    parent_watch_config(&env, std::process::id().into())
}

/// Resolves when the parent has ended. Never without one.
pub async fn ended(watch: Option<ParentWatch>) {
    let Some(watch) = watch else {
        return std::future::pending().await;
    };
    let mut parent = Process::open(watch.pid);
    if parent.told_of_its_end().await {
        return;
    }
    // The system does not tell of this one, or it has ended already.
    let mut tick = tokio::time::interval(Duration::from_millis(watch.interval_ms));
    while parent_alive(watch.pid, |_| parent.probe()) {
        tick.tick().await;
    }
}

#[cfg(unix)]
use tokio::io::{Interest, unix::AsyncFd};

const GONE: &str = "ESRCH";

#[cfg(unix)]
struct Process(Option<rustix::process::Pid>);

#[cfg(unix)]
impl Process {
    fn open(pid: u64) -> Self {
        Self(
            i32::try_from(pid)
                .ok()
                .and_then(rustix::process::Pid::from_raw),
        )
    }

    /// Waits for its end. False when the system does not tell of it.
    async fn told_of_its_end(&self) -> bool {
        let Some(end) = self.0.and_then(|pid| tell_end(pid).ok()) else {
            return false;
        };
        // SAFETY: the `AsyncFd` owns the descriptor, so it stays open and the same for as long as it is registered.
        let Ok(told) = (unsafe { AsyncFd::register_with_interest(end, Interest::READABLE) }) else {
            return false;
        };
        told.readable().await.is_ok()
    }

    fn probe(&mut self) -> Result<(), Option<String>> {
        // No system hands out such a number.
        let Some(pid) = self.0 else {
            return Err(Some(GONE.to_owned()));
        };
        rustix::process::test_kill_process(pid)
            .map_err(|e| (e == rustix::io::Errno::SRCH).then(|| GONE.to_owned()))
    }
}

/// Something that can be read once process `pid` has ended.
#[cfg(target_os = "linux")]
fn tell_end(pid: rustix::process::Pid) -> rustix::io::Result<OwnedFd> {
    use rustix::process::{PidfdFlags, pidfd_open};
    pidfd_open(pid, PidfdFlags::NONBLOCK)
}

/// Something that can be read once process `pid` has ended.
#[cfg(all(unix, not(target_os = "linux")))]
fn tell_end(pid: rustix::process::Pid) -> rustix::io::Result<OwnedFd> {
    use rustix::event::kqueue::{Event, EventFilter, EventFlags, ProcessEvents, kevent, kqueue};
    let queue = kqueue()?;
    let end = EventFilter::Proc {
        pid,
        flags: ProcessEvents::EXIT,
    };
    let end = Event::new(end, EventFlags::ADD, std::ptr::null_mut());
    let mut none: [Event; 0] = [];
    // SAFETY: the event names a process and no file descriptor, so none has to stay open for it.
    unsafe { kevent(&queue, &[end], &mut none, Some(std::time::Duration::ZERO)) }?;
    Ok(queue)
}

/// The handle is kept: Windows gives a number to a new process soon after its owner ended, but never while a handle
/// is open.
#[cfg(windows)]
enum Process {
    Open(std::os::windows::io::OwnedHandle),
    Gone,
    /// It exists and may not be opened. It counts as running, as in the original.
    Closed,
}

#[cfg(windows)]
impl Process {
    fn open(pid: u64) -> Self {
        use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
        use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

        let Ok(pid) = u32::try_from(pid) else {
            return Self::Gone;
        };
        // SAFETY: the call takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            let error = std::io::Error::last_os_error().raw_os_error();
            return if error.map(i32::cast_unsigned) == Some(ERROR_INVALID_PARAMETER) {
                Self::Gone
            } else {
                Self::Closed
            };
        }
        // SAFETY: the handle was just opened and nobody else has it.
        Self::Open(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    /// Waits for its end, on a thread that sleeps until then. False when the system does not tell of it.
    async fn told_of_its_end(&self) -> bool {
        let Self::Open(handle) = self else {
            return false;
        };
        let Ok(handle) = handle.try_clone() else {
            return false;
        };
        let wait = move || has_ended(&handle, windows_sys::Win32::System::Threading::INFINITE);
        tokio::task::spawn_blocking(wait).await.unwrap_or(false)
    }

    fn probe(&mut self) -> Result<(), Option<String>> {
        let ended = match self {
            Self::Gone => true,
            Self::Closed => false,
            Self::Open(handle) => has_ended(handle, 0),
        };
        if ended {
            Err(Some(GONE.to_owned()))
        } else {
            Ok(())
        }
    }
}

/// Whether the process ends within `wait` ms.
#[cfg(windows)]
fn has_ended(process: &std::os::windows::io::OwnedHandle, wait: u32) -> bool {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    // SAFETY: the handle is open for as long as it is borrowed.
    unsafe { WaitForSingleObject(process.as_raw_handle(), wait) == WAIT_OBJECT_0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With an interval of an hour nobody asks: the system has to tell.
    #[tokio::test]
    async fn the_system_tells_of_the_end() {
        let quiet = if cfg!(windows) {
            ["ping", "-n", "60", "127.0.0.1"].as_slice()
        } else {
            &["sleep", "60"]
        };
        let mut parent = std::process::Command::new(quiet[0])
            .args(&quiet[1..])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("it starts");
        let watch = || {
            Some(ParentWatch {
                pid: parent.id().into(),
                interval_ms: 3_600_000,
            })
        };
        let seen = tokio::spawn(ended(watch()));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!seen.is_finished(), "it still runs");
        #[cfg(unix)]
        let gone = watch();
        parent.kill().expect("it runs");
        // Not waited for yet on unix, so it is still in the table there.
        let told = tokio::time::timeout(Duration::from_secs(20), seen).await;
        told.expect("told in time").expect("no panic");
        parent.wait().expect("it has ended");
        #[cfg(unix)]
        tokio::time::timeout(Duration::from_secs(20), ended(gone))
            .await
            .expect("one that is gone already");
    }
}
