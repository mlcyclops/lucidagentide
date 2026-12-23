// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which omp binary do we actually run, and can we PROVE it runs (port of `desktop/omp_bin.ts`,
//! ADR-0330, ADR-0357, ADR-0358, ADR-0833).
//!
//! Existence is not runnability, so the order and the fallback rule live here and the probe is
//! injected. A probe that times out means "this machine is slow", never "this binary is missing".
//! The chosen binary is never the bare name `omp`: it is spawned with the agent's workspace as the
//! working folder, which Windows searches before PATH.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use lucid_base::exe_path::{is_executable, program_path};
use regex::Regex;

use crate::js;

/// How long a capability probe may take before it counts as [`ProbeVerdict::TimedOut`]. 6 seconds
/// condemned a working install on a cold, virus-scanned first launch (ADR-0358).
pub const OMP_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Can a candidate be executed?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS boolean | \"timeout\""
)]
pub enum ProbeVerdict {
    /// It ran.
    Ran,
    /// It ran and failed, or could not be started.
    Failed,
    /// It did not answer in time. NOT a failure.
    TimedOut,
}

/// What a `--version` probe observed. The default (nothing observed) is a failed probe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// Exit code, when the child exited on its own.
    pub exit_code: Option<i32>,
    /// The child was ended by a signal.
    pub signaled: bool,
    /// The spawner gave up on the child.
    pub timed_out: bool,
}

/// The one verdict rule (TS `bunProbeVerdict` and `nodeProbeVerdict`). A child that dies on a signal
/// with no exit code also reads as a timeout: trying it fails loudly at the real spawn, which beats
/// silently substituting another binary.
pub fn probe_verdict(o: ProbeOutcome) -> ProbeVerdict {
    match o {
        ProbeOutcome {
            timed_out: true, ..
        }
        | ProbeOutcome {
            exit_code: None,
            signaled: true,
            ..
        } => ProbeVerdict::TimedOut,
        ProbeOutcome {
            exit_code: Some(0), ..
        } => ProbeVerdict::Ran,
        _ => ProbeVerdict::Failed,
    }
}

/// Where the omp on PATH comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS string | null | undefined"
)]
pub enum PathOmp<'a> {
    /// Look it up on this process's PATH (absolute entries only).
    #[default]
    Lookup,
    /// This absolute path.
    At(&'a str),
    /// There is none.
    Missing,
}

/// Where omp may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "callers build it field by field, as the TS object"
)]
pub struct OmpCandidateInput<'a> {
    /// `LUCID_OMP_BIN`.
    pub env_bin: Option<&'a str>,
    /// Absolute candidates the caller already knows, probed after `env_bin`. None and blank entries
    /// are ignored.
    pub installed: &'a [Option<&'a str>],
    /// The user's home folder, for the `~/.bun/bin` fallback.
    pub home: &'a str,
    /// `.exe` on Windows, empty elsewhere.
    pub exe_suffix: &'a str,
    /// The omp on PATH.
    pub path_omp: PathOmp<'a>,
}

/// The candidate order, most specific first, without repeats. Never empty.
pub fn omp_candidates(i: &OmpCandidateInput<'_>) -> Vec<String> {
    let mut out: Vec<String> = std::iter::once(i.env_bin)
        .chain(i.installed.iter().copied())
        .flatten()
        .map(js::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .collect();
    out.push(
        Path::new(i.home)
            .join(".bun")
            .join("bin")
            .join(format!("omp{}", i.exe_suffix))
            .to_string_lossy()
            .into_owned(),
    );
    // PATH last: the one candidate that cannot be an unreadable file inside a protected install.
    match i.path_omp {
        PathOmp::Lookup => out.extend(omp_on_path()),
        PathOmp::At(p) if !p.is_empty() => out.push(p.to_owned()),
        PathOmp::At(_) | PathOmp::Missing => {}
    }
    let mut seen = HashSet::new();
    out.retain(|c| seen.insert(c.clone()));
    out
}

fn omp_on_path() -> Option<String> {
    let env: HashMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    program_path("omp", &env, platform, is_executable)
}

/// What a successful or failed resolution proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS proven and indeterminate flags"
)]
pub enum OmpProof {
    /// A probe confirmed the binary runs.
    Proven,
    /// Nothing ran, but the chosen binary only timed out: use it, never report it missing.
    Indeterminate,
    /// Every candidate failed.
    Unproven,
}

/// The outcome of [`resolve_omp_bin`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "callers read and tests build it, as the TS object"
)]
pub struct OmpResolution {
    /// The binary to spawn. Never empty, never the bare name `omp`.
    pub bin: String,
    /// How sure we are.
    pub proof: OmpProof,
    /// Probed and failed, in order.
    pub rejected: Vec<String>,
    /// Did not answer in time, in order.
    pub timed_out: Vec<String>,
}

/// The first candidate that provably runs; else the first that timed out; else the last one tried
/// (absolute, so the spawn fails in the OS's words naming it).
///
/// The TS async twin `resolveOmpBinAsync` decides identically and has no port.
///
/// # Panics
/// Never in practice: [`omp_candidates`] is never empty.
pub fn resolve_omp_bin(
    i: &OmpCandidateInput<'_>,
    mut can_run: impl FnMut(&str) -> ProbeVerdict,
) -> OmpResolution {
    let mut rejected = Vec::new();
    let mut timed_out = Vec::new();
    for c in omp_candidates(i) {
        match can_run(&c) {
            ProbeVerdict::Ran => {
                return OmpResolution {
                    bin: c,
                    proof: OmpProof::Proven,
                    rejected,
                    timed_out,
                };
            }
            ProbeVerdict::TimedOut => timed_out.push(c),
            ProbeVerdict::Failed => rejected.push(c),
        }
    }
    let (bin, proof) = match timed_out.first() {
        Some(slow) => (slow.clone(), OmpProof::Indeterminate),
        None => (
            rejected
                .last()
                .expect("omp_candidates always holds the ~/.bun/bin fallback")
                .clone(),
            OmpProof::Unproven,
        ),
    };
    OmpResolution {
        bin,
        proof,
        rejected,
        timed_out,
    }
}

/// JS `/.../i` without the `u` flag folds ASCII only against ASCII patterns, and `\b` is ASCII.
static START_FAILURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u:agent process failed to start|Executable not found in \$PATH)")
        .expect("valid pattern")
});
static OMP_BINARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u:[\\/]\.?bin[\\/]omp(\.exe)?\b|pi-coding-agent)").expect("valid pattern")
});
static ERRNO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u:\b)(ENOENT|EPERM|EACCES)(?-u:\b)").expect("valid pattern"));

/// Is this the known "omp cannot be started" failure, rather than an internal error? The errno
/// clause demands a reference to the omp executable or its package, so `~/.omp/agent/agent.db` is
/// not one.
pub fn is_omp_spawn_failure(message: &str) -> bool {
    START_FAILURE.is_match(message) || (OMP_BINARY.is_match(message) && ERRNO.is_match(message))
}

/// The report shown when no omp could be started.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a two-field value the dialog reads"
)]
pub struct OmpUnavailableReport {
    /// Dialog title.
    pub title: &'static str,
    /// Dialog body, naming every rejected path.
    pub detail: String,
}

/// Build the report from the resolution that failed.
pub fn omp_unavailable_report(r: &OmpResolution) -> OmpUnavailableReport {
    let mut lines = vec![
        "The omp agent could not be started, so no model can run. LUCID is otherwise fine: this is the one".to_owned(),
        "missing piece.".to_owned(),
        String::new(),
        "Tried, in order:".to_owned(),
    ];
    lines.extend(
        r.rejected
            .iter()
            .enumerate()
            .map(|(n, c)| format!("  {}. {c}", n + 1)),
    );
    lines.extend(
        [
            "",
            "The bundled agent is a shim that needs the bundled `bun` runtime beside it. If this install was",
            "unpacked by hand, run from a temp folder, or had its resources directory pruned, reinstall from the",
            "official installer. Otherwise install bun (https://bun.sh) and restart LUCID.",
        ]
        .map(str::to_owned),
    );
    OmpUnavailableReport {
        title: "LUCID cannot start its agent",
        detail: lines.join("\n"),
    }
}
