// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-updater`: update check, download, verification and install (port of `desktop/updater.ts` and of
//! what electron-updater did for it, ADR-A009). The design and its differences to the old app are in
//! `docs/parity/updates.md`. The loop that decides when to check and what the card says is `lucid-app`'s.

mod download;
mod feed;
mod install;
mod net;
#[cfg(windows)]
mod signature;

pub use download::{Asset, Downloaded, Release, Updates, kept_file, remove_others};
pub use feed::{REPOSITORY, Source};
/// The proxies a [`Web`] asks.
pub use hyper_util::client::proxy::matcher::Matcher as Proxies;
pub use install::{
    InstallKind, Note, Plan, StagedAppImage, Step, msi_installed, nsis_command, plan,
    running_appimage,
};
pub use net::{Channel, Web};

use std::io;
use std::path::PathBuf;

/// Why an update could not be checked or downloaded. `Display` says what happened and what to do.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No answer: no network, the server is down, or the connection was lost on the way.
    #[error("The update server could not be reached ({0}). Check the connection and try again.")]
    Offline(String),
    /// The server answered, with no file.
    #[error("The update server answered {0}. Try again later.")]
    Status(u16),
    /// An address outside the feed's hosts.
    #[error(
        "The update was stopped: {0} is not a host of the update feed. Tell your administrator."
    )]
    Refused(String),
    /// A feed that cannot be read, or that has no file for this install.
    #[error("The update feed could not be read: {0}. Try again later.")]
    Feed(String),
    /// The file is not the one the feed names.
    #[error(
        "The downloaded file is not the one the update feed names, so it was deleted. Try again later."
    )]
    Mismatch,
    /// The new version did not show that it starts, so it took no place.
    #[error("The new version does not start on this computer ({0}). The version you have stays.")]
    NoStart(String),
    /// The downloaded file was removed since.
    #[error("The downloaded update is no longer there. Check for updates again to download it.")]
    Gone,
    /// Writing the file failed.
    #[error("{}", disk_words(.path, .source))]
    Disk {
        /// What could not be written.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// Another LUCID window (or a second copy of the app) is downloading.
    #[error("Another LUCID window is downloading the update. Wait for it to finish.")]
    Busy,
    /// The client could not be set up.
    #[error("Updates cannot be checked on this system: {0}.")]
    Client(String),
}

fn disk_words(path: &std::path::Path, source: &io::Error) -> String {
    let folder = path.parent().unwrap_or(path).display();
    if matches!(
        source.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    ) {
        format!(
            "The disk is full, so the update could not be saved in {folder}. Free some space and check for updates again."
        )
    } else {
        format!(
            "The update could not be saved in {folder} ({source}). Check that folder and try again."
        )
    }
}
