// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The signals of a start (`onTerm` in `runTui` of `harness/launcher/lucid_acp.ts`), with the rules of
//! [`crate::delegate`] for the child of a mode that is passed on.
//!
//! While omp runs, SIGTERM and SIGHUP are passed on to it, so that it never outlives this program. SIGINT
//! is passed on only when stdin is not a terminal: at a terminal Ctrl-C reaches omp by itself, and omp
//! decides what it means. A signal that was set to be ignored when this program started (`nohup`) stays
//! ignored, here and in omp. Before omp exists each of the three ends the start, with exit code 130
//! (SIGINT), 143 (SIGTERM) or 129 (SIGHUP).
//!
//! On Windows the console gives Ctrl-C, Ctrl-Break and the close of the window to every process attached to
//! it, so nothing is passed on: while omp runs this program stays, to report omp's exit code. omp and all it
//! starts are in a job that ends with this program, also when it is killed. What asks to leave the job leaves it when
//! omp runs without a container, as omp's own daemon does, which other sessions share; from a container nothing leaves.
//! Before omp exists Ctrl-C and Ctrl-Break end the start with 130, a closed window with 129 and a shutdown with 143.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Watch, run_unwatched};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Watch, run_unwatched};

/// A signal that came before omp was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three signals watched")]
pub enum Caught {
    /// SIGINT.
    Int,
    /// SIGTERM.
    Term,
    /// SIGHUP.
    Hup,
}

impl Caught {
    /// The exit code of a start this signal ended: 128 plus the signal's number.
    pub const fn exit_code(self) -> i32 {
        match self {
            Self::Int => 130,
            Self::Term => 143,
            Self::Hup => 129,
        }
    }
}

/// How a start ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a child ran or it did not")]
pub enum Ended {
    /// The child ran and this is its exit code, or 128 plus the signal that ended it.
    Code(i32),
    /// A signal came before the child existed, and nothing was started.
    Before(Caught),
}

/// Whether Windows may be given `program` to start: an `.exe` only. A `.cmd` or `.bat` would be run by
/// `cmd.exe`, which reads the arguments its own way; the TypeScript launcher cannot start one either.
#[cfg(any(windows, test))]
fn is_program(program: &std::ffi::OsStr) -> bool {
    std::path::Path::new(program)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_is_given_an_exe_and_never_a_script_that_cmd_would_read() {
        for yes in ["C:\\lucid\\bun.exe", "omp.EXE"] {
            assert!(is_program(yes.as_ref()), "{yes}");
        }
        for no in ["omp", "omp.cmd", "omp.bat", "omp.exe.cmd", "cli.js"] {
            assert!(!is_program(no.as_ref()), "{no}");
        }
    }
}
