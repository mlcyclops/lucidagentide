// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One scan by the Python scanner sidecar, asked before a session starts (`probeScanner` of
//! `harness/launcher/lucid_acp.ts`).
//!
//! The request goes through `lucid_base::scanner_sidecar`, the client the engine asks as well: everything
//! but a well-formed answer is a refusal, with the reason the TypeScript gives. It is the sidecar the gate
//! inside omp asks (ADR-R012 point 6), so a passed probe says that gate can scan.

use std::time::Duration;

use lucid_base::scanner_sidecar::{Limits, Scanner};
pub use lucid_base::scanner_sidecar::{choose_sidecar_dir, scanner_spawn_spec};

pub(crate) use lucid_base::scanner_sidecar::named_python;

use crate::repo::Env;

/// How long the sidecar has to answer before it is killed.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(4000);

/// A line of the sidecar longer than this is passed over like one that is not JSON.
const MAX_LINE: u64 = 1 << 20;

/// Asks the Python sidecar for one scan. `Ok` only for a well-formed answer to that request within
/// `timeout`. The sidecar is killed before this returns.
///
/// # Errors
/// The reason, in the TypeScript client's words: no folder with `server.py`, no Python, a Python that
/// does not start, an exit before the answer, an `error` answer, a malformed answer, or no answer in time.
pub fn probe_scanner(env: &Env, repo: &str, timeout: Duration) -> Result<(), String> {
    let limits = Limits {
        timeout,
        max_answer: MAX_LINE,
    };
    Scanner::new(env.clone(), repo, limits)
        .check("lucid-acp-preflight")
        .map_err(|why| why.to_string())
}
