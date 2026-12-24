// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ending with the program that started this one, by the engine's own rule (`desktop/parent_watch.ts`):
//! `LUCID_MAIN_PID` names it, and only a definite "no such process" counts as its end.

use std::collections::HashMap;
use std::time::Duration;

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
    let mut tick = tokio::time::interval(Duration::from_millis(watch.interval_ms));
    while parent_alive(watch.pid, |_| parent.probe()) {
        tick.tick().await;
    }
}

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

    fn probe(&mut self) -> Result<(), Option<String>> {
        // No system hands out such a number.
        let Some(pid) = self.0 else {
            return Err(Some(GONE.to_owned()));
        };
        rustix::process::test_kill_process(pid)
            .map_err(|e| (e == rustix::io::Errno::SRCH).then(|| GONE.to_owned()))
    }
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

    fn probe(&mut self) -> Result<(), Option<String>> {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;

        let ended = match self {
            Self::Gone => true,
            Self::Closed => false,
            // SAFETY: the handle is open for as long as `self` holds it, and the call does not wait.
            Self::Open(handle) => unsafe {
                WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0
            },
        };
        if ended {
            Err(Some(GONE.to_owned()))
        } else {
            Ok(())
        }
    }
}
