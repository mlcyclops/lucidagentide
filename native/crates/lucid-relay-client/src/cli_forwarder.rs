//! The `lucid` command forwarder written into the per-user `WindowsApps` folder.

use std::path::Path;

/// Must match the prefix installer.nsh compares before deleting.
pub const FORWARDER_MARKER: &str = "rem LUCID-CLI-FORWARDER";

/// What `install_cli_forwarder` did, reported to the caller for logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum ForwarderOutcome {
    /// The forwarder was absent or stale and has been (re)written.
    Written,
    /// The forwarder on disk already matched the wanted text; nothing written.
    Current,
    /// A `lucid.cmd` not made by LUCID sits there; it was left untouched.
    Foreign,
    /// The installed `bin\lucid.exe` does not exist, so there is nothing to forward to.
    NoTarget,
    /// Creating the folder or writing the file failed.
    Failed,
}

impl ForwarderOutcome {
    /// The TS string form of the outcome (`"written"`, `"no-target"`, ...), used in logs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Written => "written",
            Self::Current => "current",
            Self::Foreign => "foreign",
            Self::NoTarget => "no-target",
            Self::Failed => "failed",
        }
    }
}

/// What to do with the file currently at the forwarder path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum ForwarderAction {
    /// Absent or an outdated LUCID forwarder: write the wanted text.
    Write,
    /// Already byte-identical to the wanted text: leave it.
    Current,
    /// Not a LUCID forwarder (no marker on line 2): never overwrite it.
    Foreign,
}

/// The forwarder's full text for a given installed `bin\lucid.exe`. CRLF, as cmd expects.
pub fn forwarder_script(target: &str) -> String {
    [
        "@echo off".to_string(),
        format!("{FORWARDER_MARKER}: forwards `lucid` to the installed LUCID Agent IDE. Rewritten on each app launch, removed on uninstall."),
        format!("\"{target}\" %*"),
        String::new(),
    ]
    .join("\r\n")
}

/// Decide what to do with the file currently at the forwarder path (`None` = absent). Pure.
pub fn forwarder_action(existing: Option<&str>, wanted: &str) -> ForwarderAction {
    let Some(existing) = existing else {
        return ForwarderAction::Write;
    };
    // TS: existing.split(/\r?\n/, 3)[1]?.startsWith(MARKER)
    let second = existing
        .split('\n')
        .nth(1)
        .map(|l| l.strip_suffix('\r').unwrap_or(l));
    if !second.is_some_and(|l| l.starts_with(FORWARDER_MARKER)) {
        return ForwarderAction::Foreign;
    }
    if existing == wanted {
        ForwarderAction::Current
    } else {
        ForwarderAction::Write
    }
}

/// Install or refresh the forwarder. Never panics; the outcome is for the caller to log.
pub fn install_cli_forwarder(local_app_data: &Path, resources_path: &Path) -> ForwarderOutcome {
    let target = resources_path.join("repo").join("bin").join("lucid.exe");
    if !target.exists() {
        return ForwarderOutcome::NoTarget;
    }
    let dir = local_app_data.join("Microsoft").join("WindowsApps");
    let file = dir.join("lucid.cmd");
    let wanted = forwarder_script(&target.to_string_lossy());
    let existing = std::fs::read(&file)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    match forwarder_action(existing.as_deref(), &wanted) {
        ForwarderAction::Current => ForwarderOutcome::Current,
        ForwarderAction::Foreign => ForwarderOutcome::Foreign,
        ForwarderAction::Write => {
            if std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&file, wanted))
                .is_ok()
            {
                ForwarderOutcome::Written
            } else {
                ForwarderOutcome::Failed
            }
        }
    }
}
