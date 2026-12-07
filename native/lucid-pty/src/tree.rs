// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The program's whole process tree (P-TERM.2, ADR-0801). Killing only the program lucid-pty started is not enough:
//! a Windows `.cmd` shim runs through cmd.exe with the real CLI (node, bun) as its child, and a shell's background
//! jobs are its children. Ending a terminal ends all of them.
//!
//! Windows: lucid-pty joins a job object with KILL_ON_JOB_CLOSE before it starts the program, so everything the
//! program starts (and the pseudo console host) is in the job; `kill` terminates every process in the job but this
//! one, and if lucid-pty itself is killed its job handle closes and Windows ends the rest. lucid-pty's own stdio
//! handles are made non-inheritable first, so no program in the terminal can hold the engine's pipes open.
//! Unix: portable-pty starts the program as a session leader (setsid), so its process group is its pid; `kill` sends
//! the group SIGHUP, then SIGKILL.

#[cfg(windows)]
mod imp {
    use std::mem::{size_of, size_of_val, zeroed};
    use std::ptr::null_mut;
    use winapi::shared::minwindef::{DWORD, FALSE};
    use winapi::um::handleapi::{CloseHandle, SetHandleInformation, INVALID_HANDLE_VALUE};
    use winapi::um::jobapi2::{AssignProcessToJobObject, CreateJobObjectW, QueryInformationJobObject, SetInformationJobObject};
    use winapi::um::processenv::GetStdHandle;
    use winapi::um::processthreadsapi::{GetCurrentProcess, GetCurrentProcessId, OpenProcess, TerminateProcess};
    use winapi::um::winbase::{HANDLE_FLAG_INHERIT, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    use winapi::um::winnt::{
        JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, HANDLE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    /// Process ids read from the job at once; a terminal's tree is far smaller.
    const MAX_IDS: usize = 4096;

    pub struct Tree {
        job: HANDLE,
        /// lucid-pty joined the job itself, so the program and all it starts are in it from their first instruction.
        holds_self: bool,
    }

    // The job handle is only used through thread-safe Win32 calls.
    unsafe impl Send for Tree {}
    unsafe impl Sync for Tree {}

    impl Tree {
        pub fn open() -> Tree {
            unsafe {
                for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                    let h = GetStdHandle(which);
                    if !h.is_null() && h != INVALID_HANDLE_VALUE {
                        SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
                    }
                }
                let job = CreateJobObjectW(null_mut(), null_mut());
                if job.is_null() {
                    return Tree { job, holds_self: false };
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, &mut info as *mut _ as *mut _, size_of_val(&info) as DWORD);
                let holds_self = AssignProcessToJobObject(job, GetCurrentProcess()) != FALSE;
                Tree { job, holds_self }
            }
        }

        /// After the program started: when lucid-pty could not join the job (an old Windows without nested jobs), the
        /// program joins it instead; anything it started in between is missed.
        pub fn adopt(&self, pid: u32) {
            if self.job.is_null() || self.holds_self || pid == 0 {
                return;
            }
            unsafe {
                let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, FALSE, pid);
                if !h.is_null() {
                    AssignProcessToJobObject(self.job, h);
                    CloseHandle(h);
                }
            }
        }

        /// Terminate every process in the job but lucid-pty, a few passes over in case one started another meanwhile.
        pub fn kill(&self, _pid: u32) {
            if self.job.is_null() {
                return;
            }
            let me = unsafe { GetCurrentProcessId() } as usize;
            let word = size_of::<usize>();
            for _ in 0..3 {
                // JOBOBJECT_BASIC_PROCESS_ID_LIST: two DWORD counts, then ULONG_PTR ids from offset 8.
                let mut buf = vec![0u8; 8 + MAX_IDS * word];
                let ok = unsafe { QueryInformationJobObject(self.job, JobObjectBasicProcessIdList, buf.as_mut_ptr() as *mut _, buf.len() as DWORD, null_mut()) };
                if ok == FALSE {
                    return;
                }
                let listed = u32::from_ne_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
                let ids: Vec<usize> = (0..listed.min(MAX_IDS))
                    .map(|i| {
                        let at = 8 + i * word;
                        let mut b = [0u8; 8];
                        b[..word].copy_from_slice(&buf[at..at + word]);
                        u64::from_ne_bytes(b) as usize
                    })
                    .filter(|&id| id != me && id != 0)
                    .collect();
                if ids.is_empty() {
                    return;
                }
                for id in ids {
                    unsafe {
                        let h = OpenProcess(PROCESS_TERMINATE, FALSE, id as DWORD);
                        if !h.is_null() {
                            TerminateProcess(h, 1);
                            CloseHandle(h);
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

#[cfg(unix)]
mod imp {
    pub struct Tree;

    impl Tree {
        pub fn open() -> Tree {
            Tree
        }

        pub fn adopt(&self, _pid: u32) {}

        /// The program's process group (its pid: it leads its own session) gets SIGHUP, then SIGKILL.
        pub fn kill(&self, pid: u32) {
            let Ok(pid) = libc::pid_t::try_from(pid) else { return };
            if pid <= 0 {
                return;
            }
            unsafe { libc::kill(-pid, libc::SIGHUP) };
            std::thread::sleep(std::time::Duration::from_millis(200));
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

pub use imp::Tree;
