// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How many files and sockets this process may have open. A program of macOS starts with room for 256, one of Linux
//! with 1,024, and both may raise that themselves.

use std::process::Command;

#[cfg(unix)]
mod unix {
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;
    use std::sync::OnceLock;

    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    /// macOS takes no higher one than this, `OPEN_MAX`, also where it names none.
    const MOST: Option<u64> = if cfg!(target_os = "macos") {
        Some(10_240)
    } else {
        None
    };

    /// The limits this process was started with, once they are raised.
    static BEFORE: OnceLock<Rlimit> = OnceLock::new();

    pub(super) fn raise() -> Option<u64> {
        let before = getrlimit(Resource::Nofile);
        // `None` is no limit.
        let most = match (before.maximum, MOST) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let more = before
            .current
            .is_some_and(|now| most.is_none_or(|most| now < most));
        let wanted = Rlimit {
            current: most,
            maximum: before.maximum,
        };
        if !more || setrlimit(Resource::Nofile, wanted).is_err() {
            return before.current;
        }
        // Raised twice: the first one counts.
        let _ = BEFORE.set(before);
        most
    }

    pub(super) fn give_back(command: &mut Command) {
        let Some(before) = BEFORE.get() else {
            return;
        };
        let before = Rlimit {
            current: before.current,
            maximum: before.maximum,
        };
        // SAFETY: between fork and exec it only calls `setrlimit`, which is a plain system call, and it allocates
        // nothing.
        unsafe {
            command.pre_exec(move || {
                let before = Rlimit {
                    current: before.current,
                    maximum: before.maximum,
                };
                // A program with more room than before is no reason not to start it.
                let _ = setrlimit(Resource::Nofile, before);
                Ok(())
            });
        }
    }
}

/// Raises the limit of this process to the most it may have and returns that; `None` is no limit. To be called once, as
/// the program starts.
#[cfg(unix)]
pub fn raise() -> Option<u64> {
    unix::raise()
}

/// Has `command` start with the limit this process was started with: some programs close every file they could have, or
/// cannot use one with a high number. Nothing to do on Windows, or when nothing was raised.
#[cfg_attr(windows, expect(clippy::missing_const_for_fn, reason = "not on unix"))]
pub fn give_back(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    unix::give_back(command);
    command
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;

    use rustix::process::{Resource, getrlimit};

    use super::*;

    #[test]
    fn a_program_gets_the_limit_from_before_it_was_raised() {
        let before = getrlimit(Resource::Nofile);
        assert_eq!(raise(), getrlimit(Resource::Nofile).current);
        let out = give_back(Command::new("/bin/sh").args(["-c", "ulimit -Sn"])).output();
        let said = String::from_utf8(out.expect("it runs").stdout).expect("text");
        let expected = before
            .current
            .map_or_else(|| "unlimited".to_owned(), |n| n.to_string());
        assert_eq!(said.trim(), expected);
    }
}
