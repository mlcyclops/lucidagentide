// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! In which sandbox the side process runs. The host has to say, for every start.

use std::fmt;
use std::path::{Path, PathBuf};

use super::LaunchError;
use crate::acp::{AcpSpawn, ContainedSpawn};

/// How a wrapper is told what to run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new way must be checked")]
pub enum Carries {
    /// The program and its arguments, unchanged, at the end of the wrapper's own.
    Arguments,
    /// A file the wrapper reads, named in its arguments. [`ContainedSpawn::release`] deletes it.
    RequestFile(PathBuf),
}

/// Whether the organization requires a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a policy switch")]
pub enum Isolation {
    /// It does: without one nothing starts.
    Required,
    /// It does not.
    NotRequired,
}

/// The answer to "in which sandbox".
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum Sandbox {
    /// This start, which wraps the one asked about.
    Wrapped {
        /// What to run, by absolute path. Its variables are added under those of the start.
        start: ContainedSpawn,
        /// How the wrapped program is named.
        carries: Carries,
    },
    /// There is none here, as for the chat.
    Unavailable {
        /// Why, in words for the log.
        reason: String,
        /// The managed policy.
        isolation: Isolation,
    },
}

impl fmt::Debug for Sandbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wrapped { start, carries } => f
                .debug_struct("Wrapped")
                .field("start", start)
                .field("carries", carries)
                .finish(),
            Self::Unavailable { reason, isolation } => f
                .debug_struct("Unavailable")
                .field("reason", reason)
                .field("isolation", isolation)
                .finish(),
        }
    }
}

pub(super) type Release = Option<Box<dyn FnOnce() + Send>>;

/// The start to make of `inner` under the answer of the host, and what to run once it started.
pub(super) fn contain(
    inner: AcpSpawn,
    answer: Sandbox,
) -> Result<(AcpSpawn, Release), LaunchError> {
    let (start, carries) = match answer {
        Sandbox::Wrapped { start, carries } => (start, carries),
        Sandbox::Unavailable { reason, isolation } => {
            return if isolation == Isolation::Required {
                Err(LaunchError::NoSandbox(format!(
                    "managed policy requires runtime isolation, but {reason}"
                )))
            } else if reason.trim().is_empty() {
                Err(LaunchError::NoSandbox("no reason was given".into()))
            } else {
                Ok((inner, None))
            };
        }
    };
    if let Err(problem) = wraps(&start, &carries, &inner) {
        // Nothing starts, so nothing else will.
        if let Some(release) = start.release {
            release();
        }
        return Err(LaunchError::NoSandbox(problem.into()));
    }
    let wrapped = AcpSpawn {
        cmd: start.cmd,
        args: start.args,
        cwd: inner.cwd,
        env: start.env.into_iter().chain(inner.env).collect(),
        windows_hide: true,
    };
    Ok((wrapped, start.release))
}

fn wraps(start: &ContainedSpawn, carries: &Carries, inner: &AcpSpawn) -> Result<(), &'static str> {
    if start.cmd == inner.cmd {
        return Err("the wrapped start is the program itself");
    }
    if !Path::new(&start.cmd).is_absolute() {
        return Err("the wrapper is not named by an absolute path");
    }
    match carries {
        Carries::Arguments => {
            let tail = start.args.len().checked_sub(inner.args.len() + 1);
            let unchanged = tail.is_some_and(|at| {
                start.args[at] == inner.cmd && start.args[at + 1..] == inner.args[..]
            });
            unchanged
                .then_some(())
                .ok_or("the wrapped start does not carry the program and its arguments unchanged")
        }
        Carries::RequestFile(file) => {
            let name = file.to_string_lossy();
            let named = start.args.iter().any(|a| a.contains(&*name));
            (!name.is_empty() && named && file.is_file())
                .then_some(())
                .ok_or("the request file of the wrapper is missing or not named")
        }
    }
}
