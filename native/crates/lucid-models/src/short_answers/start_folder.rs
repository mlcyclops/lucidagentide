// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The folder omp starts in: LUCID's own, with nothing but an empty `tsconfig.json` in it. Only the session gets the workspace.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::LaunchError;

/// What is in it: name and content.
#[cfg(not(windows))]
const FILES: [(&str, &str); 1] = [("tsconfig.json", "{}\n")];
/// What is in it: name and content. Windows has no `/dev/null` to name as Bun's settings.
#[cfg(windows)]
const FILES: [(&str, &str); 2] = [("tsconfig.json", "{}\n"), (BUNFIG, "")];
#[cfg(windows)]
const BUNFIG: &str = "bunfig.toml";

/// A folder made for one start. Removed when dropped, unless something was put into it.
#[derive(Debug)]
pub(super) struct StartFolder(PathBuf);

impl StartFolder {
    /// Make one in `parent`, a folder of LUCID's own. Making it fails on anything that is there
    /// already, so it is new and no link, and only the user may write to it.
    pub(super) fn new(parent: &Path) -> Result<Self, LaunchError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let failed = |error: io::Error| {
            LaunchError::StartFolder(format!("no folder in {}: {error}", parent.display()))
        };
        if !parent.is_absolute() {
            return Err(failed(io::Error::other("not an absolute path")));
        }
        let parent = fs::canonicalize(parent).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&parent).map_err(failed)?.permissions().mode();
            // Writable by everybody and not sticky: anybody could put another folder in its place.
            if mode & 0o1002 == 0o002 {
                return Err(failed(io::Error::other("everybody may write to it")));
            }
        }
        #[cfg_attr(not(unix), expect(unused_mut, reason = "the mode is set on unix"))]
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = parent.join(format!("omp-start-{}-{n}", std::process::id()));
            match builder.create(&folder) {
                Ok(()) => {
                    let folder = Self(folder);
                    let mut options = OpenOptions::new();
                    options.write(true).create_new(true);
                    for (name, content) in FILES {
                        let mut file = options.open(folder.0.join(name)).map_err(failed)?;
                        file.write_all(content.as_bytes()).map_err(failed)?;
                    }
                    return Ok(folder);
                }
                // Left by a process that had this pid.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(failed(e)),
            }
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    /// Empty settings for Bun, by an absolute path.
    #[cfg_attr(
        not(windows),
        expect(clippy::unused_self, reason = "a file in it on Windows")
    )]
    pub(super) fn bun_settings(&self) -> PathBuf {
        #[cfg(windows)]
        return self.0.join(BUNFIG);
        #[cfg(not(windows))]
        PathBuf::from("/dev/null")
    }
}

impl Drop for StartFolder {
    fn drop(&mut self) {
        // Anything else in it stays, and the folder with it.
        for (name, _) in FILES {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
