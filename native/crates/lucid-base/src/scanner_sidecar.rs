// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The security gate's decision on one text, asked of the Python scanner sidecar
//! (`harness/security/gate.ts` and `scanner_client.ts`; the contract is DECISIONS.md ADR-0002).
//!
//! The sidecar is started as `<python> -E -s -B server.py` in its own folder with a filtered environment and
//! speaks one JSON line per request and per answer. The Python scanner decides what it finds (ADR-R008);
//! here its findings become a [`GateDecision`], and everything that is not a well-formed answer to the
//! request in time becomes a decision that blocks. Nothing here writes a log, and the sidecar's stderr is
//! discarded, so no part of a scanned text leaves through either.

mod client;
mod gate;
mod sidecar;
mod start;

pub use client::{Limits, ScanAnswer, ScanUnavailable, Scanner, Wait};
pub use gate::{
    Finding, FindingType, GateDecision, GatePolicy, Severity, TrustLabel, scan_and_decide,
    scan_and_decide_large, scan_and_decide_waiting,
};
pub use start::{
    DirSource, SidecarDir, SpawnSpec, choose_sidecar_dir, named_python, resolve_sidecar_dir,
    scanner_spawn_spec,
};
