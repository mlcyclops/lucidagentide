// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A folder for tests whose path is short on every system. The path of a socket file may have 103 bytes on macOS and
//! 107 on Linux, and the folder for temporary files can take all of that by itself.

use std::io;
use std::path::{Path, PathBuf};

/// An empty folder of this user that goes when this value does.
#[derive(Debug)]
pub struct ShortFolder(PathBuf);

impl ShortFolder {
    /// A new one with a random name: directly under `/tmp` on Unix, among the temporary files elsewhere.
    ///
    /// # Errors
    /// The system gives no random name, or the folder cannot be made.
    pub fn new() -> io::Result<Self> {
        let mut name = [0; 4];
        getrandom::fill(&mut name)?;
        let among = if cfg!(unix) {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let path = among.join(format!("l{:08x}", u32::from_ne_bytes(name)));
        // Not one that is there already: that is somebody else's.
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&path)?;
        #[cfg(not(unix))]
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }

    /// Where it is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ShortFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_socket_file_fits_whatever_the_folder_for_temporary_files_is() {
        let folder = ShortFolder::new().expect("a folder");
        let path = folder.path().to_owned();
        assert!(path.as_os_str().len() <= 14, "{path:?}");
        let file = path.join("a").join("daemon.sock");
        std::fs::create_dir(path.join("a")).expect("it can be written to");
        std::os::unix::net::UnixListener::bind(file).expect("it fits");
        drop(folder);
        assert!(!path.exists(), "it goes with the test");
    }
}
