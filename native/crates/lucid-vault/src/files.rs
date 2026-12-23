// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Bounded reads of small files other programs write too.

use std::fs::{File, Metadata};
use std::io::{self, Read as _};
use std::path::Path;

use crate::secret_fallback::{Access, open_existing};

/// Opens a regular file. The metadata is of the opened file, never of the name.
pub(crate) fn open_regular(path: &Path) -> io::Result<(File, Metadata)> {
    let file = open_existing(path, Access::Read)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok((file, meta))
}

/// Reads an open file of at most `max` bytes.
pub(crate) fn read_open(file: File, max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > max) {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "the file is too large",
        ));
    }
    Ok(bytes)
}

/// Reads a regular file of at most `max` bytes.
pub(crate) fn read_bounded(path: &Path, max: u64) -> io::Result<(Vec<u8>, Metadata)> {
    let (file, meta) = open_regular(path)?;
    Ok((read_open(file, max)?, meta))
}
