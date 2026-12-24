// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The single-writer guard. The LUCID app holds the knowledge graph in memory and overwrites the file on its next
//! save, so `sync` writes the store only while the app is not running (unless `--force`). Reading never needs it.

use std::path::PathBuf;
use std::process::Command;

/// The macOS app's executable, as `ps` shows it.
const MAC_EXECUTABLE: &str = "LucidAgentIDE.app/Contents/MacOS/LucidAgentIDE";
/// The Windows app's image name.
const WINDOWS_IMAGE: &str = "lucidagentide.exe";

/// Is the LUCID app running?
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AppState {
    Running,
    Stopped,
    /// The process list could not be read; the reason.
    Unknown(String),
}

impl AppState {
    /// A short word for `status`.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Running => "running".to_owned(),
            Self::Stopped => "not running".to_owned(),
            Self::Unknown(why) => format!("unknown ({why})"),
        }
    }
}

/// Lists processes with the system's own tool (by absolute path) and looks for the app.
pub(crate) fn lucid_app_state() -> AppState {
    let (program, args): (PathBuf, &[&str]) = if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        (
            root.join("System32").join("tasklist.exe"),
            &["/FI", "IMAGENAME eq LucidAgentIDE.exe", "/FO", "CSV", "/NH"][..],
        )
    } else if cfg!(target_os = "macos") {
        (PathBuf::from("/bin/ps"), &["-axww", "-o", "comm="][..])
    } else {
        (PathBuf::from("/bin/ps"), &["-eo", "args="][..])
    };
    match Command::new(&program).args(args).output() {
        Ok(out) if out.status.success() => {
            let listing = String::from_utf8_lossy(&out.stdout);
            if listing_shows_app(&listing) {
                AppState::Running
            } else {
                AppState::Stopped
            }
        }
        Ok(out) => AppState::Unknown(format!("{} exited with {}", program.display(), out.status)),
        Err(e) => AppState::Unknown(format!("{}: {e}", program.display())),
    }
}

/// Does a process listing show the app? macOS: a line holding the app bundle's executable path. Windows: a
/// `tasklist` CSV row of `LucidAgentIDE.exe`. Elsewhere: a command line naming `LucidAgentIDE`.
fn listing_shows_app(listing: &str) -> bool {
    if cfg!(windows) {
        listing
            .lines()
            .any(|line| line.trim_start_matches('"').to_ascii_lowercase().starts_with(WINDOWS_IMAGE))
    } else if cfg!(target_os = "macos") {
        listing.lines().any(|line| line.contains(MAC_EXECUTABLE))
    } else {
        listing.lines().any(|line| line.contains("LucidAgentIDE"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listing_check_finds_only_the_app() {
        let running = if cfg!(windows) {
            "\"LucidAgentIDE.exe\",\"4242\",\"Console\",\"1\",\"150,000 K\"\r\n"
        } else {
            "/sbin/launchd\n/Applications/LucidAgentIDE.app/Contents/MacOS/LucidAgentIDE\n/usr/bin/ssh\n"
        };
        assert!(listing_shows_app(running));
        let stopped = if cfg!(windows) {
            "INFO: No tasks are running which match the specified criteria.\r\n"
        } else {
            "/sbin/launchd\n/Applications/LucidAgentIDE.app/Contents/Resources/runtimes/bun\n/usr/bin/ssh\n"
        };
        if cfg!(any(windows, target_os = "macos")) {
            assert!(!listing_shows_app(stopped), "a helper inside the bundle is not the app");
        }
    }
}
