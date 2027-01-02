// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which container a session gets on Windows, and what is said when it gets none (the Windows part of `resolveBackend`,
//! `windowsFallbacks`, `coverEngineFiles`, `windowsCommandLineVerdict` and `runtimeProbeVerdict` of
//! `harness/runs/sandbox_exec.ts`).
//!
//! Everything here is decided from what it is given; [`super::windows_host`] looks at the machine.

use std::io;
use std::process::Command;

use lucid_base::child::Held;
use lucid_models::engine_discovery::engine_files_dir;

use super::folders::real_place;
use super::mxc::Mxc;
use super::win_paths::{dirname, overlap};
use super::{
    Backend, BackendResolution, REFUSING, REQUIRED, Resolved, SandboxCtx, sandbox_disclosure,
};
use crate::start_folder::real_path;

/// Why a container was not used (`SandboxFallbackKind`), the one the user can do most about first
/// (`FALLBACK_RANK`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum FallbackKind {
    /// The user turned the sandbox off.
    UserOff,
    /// Windows needs a step by an administrator first.
    MxcPrepPending,
    /// The executor's container cannot reach the proxy.
    MxcLoopback,
    /// The executor's smallest container failed.
    MxcRoundTrip,
    /// The executor's files are not the pinned ones.
    MxcRefused,
    /// The executor did not say what it can do.
    MxcNoProbe,
    /// The helper's container cannot reach the proxy.
    HelperLoopback,
    /// The helper's smallest container failed.
    HelperProbe,
    /// There is no executor.
    MxcNotStaged,
    /// There is no helper.
    HelperMissing,
}

impl FallbackKind {
    /// The name the TypeScript gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::UserOff => "user-off",
            Self::MxcPrepPending => "mxc-prep-pending",
            Self::MxcLoopback => "mxc-loopback",
            Self::MxcRoundTrip => "mxc-round-trip",
            Self::MxcRefused => "mxc-refused",
            Self::MxcNoProbe => "mxc-no-probe",
            Self::HelperLoopback => "helper-loopback",
            Self::HelperProbe => "helper-probe",
            Self::MxcNotStaged => "mxc-not-staged",
            Self::HelperMissing => "helper-missing",
        }
    }
}

/// One reason a container was not used (`SandboxFallback`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrored from the TS interface")]
pub struct Fallback {
    /// What kind of reason.
    pub kind: FallbackKind,
    /// What was seen.
    pub detail: String,
}

impl Fallback {
    pub(super) fn new(kind: FallbackKind, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Self { kind, detail }
    }
}

/// What this machine has to contain a session with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct Runtimes {
    /// The MXC executor, or why it is not offered.
    pub mxc: Result<Mxc, Option<Fallback>>,
    /// `lucid-appcontainer.exe` by its absolute path, or why it is not offered. `Err(None)`: there is none.
    pub helper: Result<String, Option<Fallback>>,
    /// Why one of the two is there and is not trusted to be started.
    pub untrusted: Option<String>,
}

/// The container of a session: the executor's, else the helper's, each only when its smallest container works here.
/// With neither, the disclosed passthrough, or a refusal: under a policy that requires isolation, and when a program
/// that would contain is there and not trusted.
pub(super) fn resolve(
    found: &Runtimes,
    mxc_works: &dyn Fn(&Mxc) -> Result<(), String>,
    helper_works: &dyn Fn(&str) -> bool,
    required: Requirement,
) -> BackendResolution {
    let required = required == Requirement::Isolation;
    let isolating = |backend| {
        Ok(Resolved {
            backend,
            disclosed: false,
            required,
            fallback: Vec::new(),
        })
    };
    let mut why = Vec::new();
    match &found.mxc {
        Ok(mxc) => match mxc_works(mxc) {
            Ok(()) => return isolating(Backend::Mxc(mxc.clone())),
            Err(seen) => why.push(Fallback::new(
                FallbackKind::MxcRoundTrip,
                format!("MXC round trip failed: {seen}"),
            )),
        },
        Err(reason) => why.extend(reason.clone()),
    }
    why.push(match &found.helper {
        Ok(helper) if helper_works(helper) => {
            return isolating(Backend::AppContainer(helper.clone()));
        }
        Ok(helper) => Fallback::new(
            FallbackKind::HelperProbe,
            format!("lucid-appcontainer helper failed its containment probe ({helper})"),
        ),
        Err(Some(reason)) => reason.clone(),
        Err(None) => Fallback::new(
            FallbackKind::HelperMissing,
            "lucid-appcontainer helper not built (`make build-appcontainer`)",
        ),
    });
    why.sort_by_key(|f| f.kind);
    let user_off = why.iter().any(|f| f.kind == FallbackKind::UserOff);
    if let Some(reason) = found.untrusted.as_ref().filter(|_| !user_off) {
        return Err(format!("{reason} - {REFUSING}"));
    }
    if required {
        return Err(format!("{REQUIRED} {}", cause(&why, found.helper.is_ok())));
    }
    Ok(Resolved {
        backend: Backend::Noop,
        disclosed: true,
        required,
        fallback: why,
    })
}

/// Whether the organization's policy lets a session run without a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Requirement {
    None,
    Isolation,
}

/// Why there is no container when nothing for one is installed.
pub(super) const NO_HELPER: &str = "the lucid-appcontainer helper is not installed (Windows AppContainer; `<repo>/bin/lucid-appcontainer.exe`, built by `make build-appcontainer`)";

/// What a policy that requires isolation is told: the executor's own reason when it is there and held back, else the
/// helper's.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one yes or no of the host"
)]
fn cause(why: &[Fallback], helper: bool) -> String {
    use FallbackKind as K;
    let own = why.first().filter(|f| {
        // The TypeScript says of a helper without its exemption that it is not installed.
        matches!(
            f.kind,
            K::MxcPrepPending
                | K::MxcLoopback
                | K::MxcRoundTrip
                | K::MxcRefused
                | K::MxcNoProbe
                | K::HelperLoopback
        )
    });
    match own {
        Some(f) => f.detail.clone(),
        None if helper => "the lucid-appcontainer helper failed its containment probe on this host - the smallest real AppContainer could not be established (profile creation or the workspace ACL grant refused); exec would be fail-closed blocked by the helper anyway".to_owned(),
        None => NO_HELPER.to_owned(),
    }
}

/// The lines about a session that runs without a container: why, then what still holds. The TypeScript's sentence says
/// that no container is there or that each failed its check, so it is used only for those reasons.
pub(super) fn passthrough_lines(why: &Fallback) -> Vec<String> {
    use FallbackKind as K;
    let first = format!(
        "[sandbox] not isolated ({}): {}",
        why.kind.name(),
        why.detail
    );
    let second = match why.kind {
        K::MxcRoundTrip | K::MxcRefused | K::MxcNoProbe | K::HelperProbe | K::MxcNotStaged | K::HelperMissing => sandbox_disclosure("win32"),
        K::UserOff | K::MxcPrepPending | K::MxcLoopback | K::HelperLoopback => "[sandbox] exec is NOT runtime-isolated on this platform (win32). The argv gate + in-process scanner gate still apply (ADR-0157 P-SANDBOX.1).".to_owned(),
    };
    vec![first, second]
}

/// `program` by its absolute path, to be run outside every container for a check: in its own folder, whatever folder
/// `lucid` was started in.
pub(super) fn check_command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.current_dir(dirname(program));
    command
}

/// Whether one of the two is, holds or lies in the other, by name or by their real places.
pub(super) fn meet(a: &str, b: &str) -> bool {
    overlap(a, b) || overlap(&place(a), &place(b))
}

/// Where `path` really is, as far as it is there.
pub(super) fn place(path: &str) -> String {
    if cfg!(windows) {
        real_path(path)
    } else {
        real_place(path)
    }
}

/// Why a container cannot be given the folders of this start, or `None` when it can: Windows gives folders one by one,
/// and nothing can be hidden inside one. So none may be, hold or lie in the folder of the engines' token files, by name
/// or by its real place, and none may hold a token file of an older engine. `program` counts with its folder, which
/// the helper gives too.
pub(super) fn folder_refusal(ctx: &SandboxCtx, program: &str) -> Option<String> {
    let folder = engine_files_dir(std::path::Path::new(&ctx.home));
    let folder = folder.to_string_lossy();
    let program = dirname(program);
    let mut given = ctx
        .windows_folders()
        .chain([program])
        .filter(|p| !p.is_empty() && *p != ".");
    if let Some(path) = given.clone().find(|p| meet(p, &folder)) {
        return Some(format!(
            "{path} is, holds or lies in LUCID's engine folder ({folder}), which the sandbox is never given; choose another folder"
        ));
    }
    given.find_map(|path| {
        let file = ctx.hidden.iter().find(|file| meet(file, path))?;
        Some(format!(
            "the sandbox would be given {path}, and {file} in it holds the access of a running LUCID engine, which a Windows sandbox cannot hide: close that LUCID, or delete the file when it no longer runs - refusing to start"
        ))
    })
}

/// Why Windows would not start `cmd` with `args`, or `None` when the command line fits: an upper bound with each
/// argument quoted and each quote and backslash escaped.
pub(crate) fn too_long(cmd: &str, args: &[String]) -> Option<String> {
    const MOST: usize = 32_767;
    let length: usize = std::iter::once(cmd)
        .chain(args.iter().map(String::as_str))
        .map(|a| a.encode_utf16().count() + a.matches(['"', '\\']).count() + 3)
        .sum();
    (length > MOST).then(|| {
        format!(
            "the contained command line would be {length} characters, over the Windows limit of {MOST}"
        )
    })
}

/// Whether the agent answered `--version` inside its container.
///
/// # Errors
/// What was seen instead.
pub(crate) fn runtime_verdict(done: io::Result<Held>) -> Result<(), String> {
    let r = match done {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            return Err("the contained agent runtime did not answer --version in time".to_owned());
        }
        Err(e) => {
            return Err(format!(
                "the contained agent runtime could not be probed ({e})"
            ));
        }
    };
    if r.code != Some(0) {
        // The code of a crash (0xC0000142) is a negative number here.
        let code = r.code.map(i32::cast_unsigned);
        let code = code.map_or_else(|| "abnormally".to_owned(), |c| c.to_string());
        let text = String::from_utf8_lossy(&r.stderr);
        let lines: Vec<&str> = text.trim().lines().filter(|l| !l.is_empty()).collect();
        let last = lines[lines.len().saturating_sub(2)..].join(" | ");
        let last: String = last.chars().take(300).collect();
        let colon = if last.is_empty() { "" } else { ": " };
        return Err(format!(
            "the contained agent runtime exited {code}{colon}{last}"
        ));
    }
    if String::from_utf8_lossy(&r.stdout).trim().is_empty() {
        return Err(
            "the contained agent runtime printed no version (stdio not carried)".to_owned(),
        );
    }
    Ok(())
}
