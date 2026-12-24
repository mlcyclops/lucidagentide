// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one error type. Its `Display` text is the one-line reason the binary prints before it exits non-zero.

use std::io;
use std::path::Path;

use lucid_vault::fips_crypto::CryptoError;

/// Why a command stopped.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A file or folder could not be read or written: the path and the system's reason.
    #[error("{0}: {1}")]
    Io(String, #[source] io::Error),
    /// Anything else, already worded for the user.
    #[error("{0}")]
    Msg(String),
}

impl Error {
    /// An error worded for the user.
    pub(crate) fn msg(text: impl Into<String>) -> Self {
        Self::Msg(text.into())
    }

    /// Maps an I/O failure on `path`.
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |e| Self::Io(path.display().to_string(), e)
    }
}

impl From<CryptoError> for Error {
    fn from(e: CryptoError) -> Self {
        Self::Msg(format!("crypto: {e}"))
    }
}

/// Result of this crate.
pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;
