// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The feed writer of `cargo xtask package` itself, compiled into the updater's tests, so that the feed they read
//! has the form and the file names a release has.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What the writer takes from its parent in `xtask`.
type Result<T, E = String> = std::result::Result<T, E>;

#[path = "../../../../xtask/src/package/feed.rs"]
mod feed;

/// Writes the `latest*.yml` of `files` into `work`.
pub(super) fn write_feeds(work: &Path, files: &[PathBuf], version: &str) -> Result<()> {
    feed::write(work, files, version, SystemTime::now())
}
