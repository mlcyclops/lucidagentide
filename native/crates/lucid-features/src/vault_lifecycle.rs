// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Plaintext the engine wrote for a moment does not outlive the engine (port of
//! `desktop/vault_lifecycle.ts`): a `.env` that was filled for some minutes, the folder of a request to a
//! vault destination, and the folder of the fallback for pasting a secret. Each cleans up after itself; these
//! two calls cover an engine that ended first. Neither fails, and neither prints more than counts.

use lucid_vault::secret_fallback::{
    FALLBACK_DIR_PREFIX, HostEnv, SweepOptions, sweep_orphan_temp_dirs,
};
use serde::Serialize;

use crate::vault_destinations::REQUEST_DIR_PREFIX;
use crate::vault_env_import::{EnvFiles, Reblanked};

/// What a cleanup did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CleanupReport {
    /// `.env` files that were blanked again.
    pub reblanked: usize,
    /// Those that could not be.
    pub reblank_failed: usize,
    /// Folders that were overwritten and removed.
    pub swept: usize,
    /// Folders of a running engine, or that could not be removed.
    pub kept: usize,
}

fn cleanup(env: Reblanked, sweep: &SweepOptions<'_>) -> CleanupReport {
    let temp = sweep_orphan_temp_dirs(&[FALLBACK_DIR_PREFIX, REQUEST_DIR_PREFIX], sweep);
    CleanupReport {
        reblanked: env.reblanked,
        reblank_failed: env.failed,
        swept: temp.removed,
        kept: temp.kept,
    }
}

/// At start, before anything else: what an engine that crashed or was killed left.
pub fn startup_cleanup(files: &EnvFiles, host: HostEnv) -> CleanupReport {
    cleanup(files.reblank_journal(), &SweepOptions::new(host))
}

/// At shutdown: everything this engine wrote, its own folders too.
pub fn shutdown_cleanup(files: &EnvFiles, host: HostEnv) -> CleanupReport {
    let sweep = SweepOptions {
        include_own: true,
        ..SweepOptions::new(host)
    };
    cleanup(files.unmaterialize_all(), &sweep)
}
