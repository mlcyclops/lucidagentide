// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-appcontainer.exe` of the package: starts `tools/appcontainer/lucid_appcontainer.ts` on the package's own Bun,
//! with the same arguments, streams and exit code. The released app compiles that script together with a Bun of its
//! own; the package has one already.
//!
//! Both are named by their place beside this program. When it is ended, the helper ends with it. Any failure exits
//! with 1 and starts nothing. Ctrl+C is for the session: this program goes on until that ends.

use std::process::ExitCode;

fn main() -> ExitCode {
    match start() {
        Ok(code) => code,
        Err(e) => {
            #[expect(clippy::print_stderr, reason = "the caller reads why from stderr")]
            {
                eprintln!("[lucid-appcontainer] FAIL-CLOSED: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn start() -> std::io::Result<ExitCode> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Takes Ctrl+C and Ctrl+Break, and leaves the closing of the window and the end of the Windows session to the system.
#[cfg(windows)]
unsafe extern "system" fn keep_running(event: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};

    matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT).into()
}

#[cfg(windows)]
fn start() -> std::io::Result<ExitCode> {
    use std::process::Command;

    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    let exe = std::env::current_exe()?;
    // <resources>/repo/bin/lucid-appcontainer.exe
    let repo = exe.ancestors().nth(2).ok_or(std::io::ErrorKind::NotFound)?;
    let tool = repo.join("tools").join("appcontainer");
    let bun = repo.with_file_name("runtimes").join("bun.exe");
    // Not `SetConsoleCtrlHandler(None, 1)`: every program started from here would then ignore the keys too.
    // SAFETY: `keep_running` has the signature the system calls, and stays for the life of this program.
    if unsafe { SetConsoleCtrlHandler(Some(keep_running), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut child = Command::new(bun)
        // The working folder may be the agent's: its bunfig.toml, .env and tsconfig.json are not for this program.
        .arg(format!(
            "--config={}",
            tool.join("empty_bunfig.toml").display()
        ))
        .arg("--no-env-file")
        .arg(format!(
            "--tsconfig-override={}",
            tool.join("empty_tsconfig.json").display()
        ))
        .arg(tool.join("lucid_appcontainer.ts"))
        .args(std::env::args_os().skip(1))
        .env_remove("BUN_OPTIONS")
        .spawn()?;
    let job = match job::with(&child) {
        Ok(job) => job,
        Err(e) => {
            child.kill()?;
            return Err(e);
        }
    };
    let status = child.wait()?;
    drop(job);
    // An exit code of Windows is 32 bits, ExitCode holds 8: `exit` takes all of them.
    std::process::exit(status.code().unwrap_or(1))
}

#[cfg(windows)]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "Win32 takes the size of a small struct as u32"
)]
mod job {
    use std::io;
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use std::process::Child;
    use std::ptr;

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    /// A job that ends `child`, and only it, when the handle closes, which the system does also when this process is
    /// killed. What the child starts is not in it, as without this program.
    pub(super) fn with(child: &Child) -> io::Result<OwnedHandle> {
        // SAFETY: both arguments may be null: no attributes, no name.
        let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: just opened, and nobody else owns it.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: `info` is the struct this class takes, with its size.
        let set = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both handles are open.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}
