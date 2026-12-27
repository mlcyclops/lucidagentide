// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/config` answers without waiting for omp (`docs/parity/lean-start.md`). A list from before its start has
//! `asOf`, the time omp gave it; the caller shows it and asks again for omp's own.

use serde_json::Value;

/// Answers when omp has given its list.
pub(crate) const FRESH_CONFIG: &str = "/api/config?fresh=1";

/// Whether this answer of `/api/config` is from before omp's start.
pub(crate) fn list_is_old(body: &str) -> bool {
    serde_json::from_str(body).is_ok_and(|v| is_old(&v))
}

/// The same for a parsed answer.
pub(crate) fn is_old(answer: &Value) -> bool {
    answer.get("asOf").is_some()
}
