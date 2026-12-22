// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure layer of the Settings "Import from .env" card (`desktop/renderer/vault_env_view.ts`,
//! plus the toast texts of `vault_env_panel.ts`): the wire shapes of `/api/vault/env/*`, what is
//! ticked by default, and every text the card and its toasts show. Names, slots and last-4 only:
//! no shape here carries a value.

use serde_json::Value;

/// The Settings card name (`data-sec`).
pub const VAULT_ENV_SEC: &str = "vaultEnv";
/// The card header title.
pub const TITLE: &str = "Import from .env";
/// The card header sub line.
pub const SUB: &str = "workspace secrets \u{b7} names only";
/// The intro note, in three runs: before the bold file name, the file name, after it.
pub const INTRO: [&str; 3] = [
    "Move the secrets in this workspace's",
    ".env",
    "file into the encrypted vault. Git tokens (GITHUB_TOKEN, GH_TOKEN, GITLAB_TOKEN, AZURE_DEVOPS_EXT_PAT) fill the per-host git slots, provider keys fill their provider, and everything else becomes a secret of this workspace that agent sessions here receive as environment variables. Only names and the last 4 characters are ever shown.",
];
/// The scan button.
pub const SCAN: &str = "Scan .env";
/// The import button.
pub const IMPORT: &str = "Import selected";
/// The badge before the committed warning.
pub const ROTATE_BADGE: &str = "rotate";
/// The temporary write button.
pub const WRITE_NOW: &str = "Write now";
/// The re-blank button.
pub const BLANK_NOW: &str = "Blank now";
/// The duration choices of the temporary write, in minutes, with their labels.
pub const MINUTES: [(u32, &str); 3] = [(5, "5 minutes"), (15, "15 minutes"), (60, "1 hour")];
/// The default duration, in minutes.
pub const DEFAULT_MINUTES: u32 = 15;

/// Which vault slot a name fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Slot {
    /// A per-host git token slot.
    GitHost,
    /// A provider's API key.
    ProviderKey,
    /// A secret of this workspace.
    Workspace,
}

/// How the scanned value compares with what the slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Status {
    /// The slot is empty.
    New,
    /// The slot already holds this value.
    Same,
    /// The slot holds a different value.
    Replaces,
}

/// A badge's color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tone {
    /// Green.
    Ok,
    /// Muted.
    None,
    /// Amber.
    Warn,
    /// Red.
    Danger,
}

/// One `NAME=` line of the file, as the engine planned it (`EnvScanRow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvScanRow {
    /// The variable name.
    pub name: String,
    /// The slot it fills.
    pub slot: Slot,
    /// The git host of a git token slot.
    pub host: Option<String>,
    /// The last four characters (absent or empty: none shown).
    pub last4: Option<String>,
    /// Compared with the stored value.
    pub status: Status,
    /// Why it cannot be imported (absent or empty: it can).
    pub blocked: Option<String>,
    /// A provider or git name of a repository file, kept as a workspace override.
    pub from_repo: bool,
}

/// A scan (`EnvScan`), minus the fields the card does not show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvScan {
    /// The file name, as `.env`.
    pub file: String,
    /// The file is there.
    pub exists: bool,
    /// One per name, in file order.
    pub rows: Vec<EnvScanRow>,
    /// The line numbers that could not be read, as the original prints them.
    pub problems: Vec<String>,
    /// Git ignores the file.
    pub ignored: bool,
    /// Git history ever held the file (`None`: unknown).
    pub committed: Option<bool>,
    /// Git tracks the file.
    pub tracked: bool,
}

/// An import's outcome (`EnvImportResult`), names and reasons only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvImportResult {
    /// The names moved into the vault.
    pub imported: Vec<String>,
    /// The names not moved, with why.
    pub skipped: Vec<(String, String)>,
    /// The file now keeps `NAME=` placeholders only.
    pub blanked: bool,
    /// The file was added to `.gitignore`.
    pub gitignored: bool,
    /// Git history ever held the file.
    pub committed: Option<bool>,
    /// A blank or `.gitignore` step that failed after the store (absent or empty: none).
    pub file_problem: Option<String>,
}

/// An import summary toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The toast title.
    pub title: &'static str,
    /// The toast body.
    pub desc: String,
    /// `Ok` or `Warn`.
    pub tone: Tone,
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// A JS truthy string member.
fn truthy(v: &Value, k: &str) -> Option<String> {
    text(v, k).filter(|s| !s.is_empty())
}

/// A number as JS `String(n)` prints it, for the line numbers the engine sends.
fn js_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "integral and in range"
        )]
        let i = n as i64;
        i.to_string()
    } else {
        n.to_string()
    }
}

fn row_from(v: &Value) -> Option<EnvScanRow> {
    let slot = match v.get("slot")?.as_str()? {
        "git-host" => Slot::GitHost,
        "provider-key" => Slot::ProviderKey,
        "workspace" => Slot::Workspace,
        _ => return None,
    };
    let status = match v.get("status")?.as_str()? {
        "new" => Status::New,
        "same" => Status::Same,
        "replaces" => Status::Replaces,
        _ => return None,
    };
    Some(EnvScanRow {
        name: text(v, "name")?,
        slot,
        host: text(v, "host"),
        last4: truthy(v, "last4"),
        status,
        blocked: truthy(v, "blocked"),
        from_repo: v.get("fromRepo") == Some(&Value::Bool(true)),
    })
}

/// Read a scan reply's `data`; `None` when it is not the shape the engine sends.
pub fn scan_from(v: &Value) -> Option<EnvScan> {
    let rows = v
        .get("rows")?
        .as_array()?
        .iter()
        .map(row_from)
        .collect::<Option<Vec<_>>>()?;
    let problems = v
        .get("problems")?
        .as_array()?
        .iter()
        .map(|p| p.get("line").and_then(Value::as_f64).map(js_num))
        .collect::<Option<Vec<_>>>()?;
    Some(EnvScan {
        file: text(v, "file")?,
        exists: v.get("exists")?.as_bool()?,
        rows,
        problems,
        ignored: v.get("ignored").and_then(Value::as_bool).unwrap_or(false),
        committed: v.get("committed").and_then(Value::as_bool),
        tracked: v.get("tracked").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Read an import reply's `data`; `None` when it is not the shape the engine sends.
pub fn import_from(v: &Value) -> Option<EnvImportResult> {
    let imported = v
        .get("imported")?
        .as_array()?
        .iter()
        .map(|i| text(i, "name"))
        .collect::<Option<Vec<_>>>()?;
    let skipped = v
        .get("skipped")?
        .as_array()?
        .iter()
        .map(|s| Some((text(s, "name")?, text(s, "reason")?)))
        .collect::<Option<Vec<_>>>()?;
    Some(EnvImportResult {
        imported,
        skipped,
        blanked: v.get("blanked") == Some(&Value::Bool(true)),
        gitignored: v.get("gitignored") == Some(&Value::Bool(true)),
        committed: v.get("committed").and_then(Value::as_bool),
        file_problem: truthy(v, "fileProblem"),
    })
}

/// Would importing this row overwrite one of the user's own saved global keys?
pub fn replaces_global(r: &EnvScanRow) -> bool {
    r.status == Status::Replaces && r.slot != Slot::Workspace
}

/// Ticked by default (and what the one-time offer counts): importable, not already stored, never
/// replacing a saved global key, never a repository file's provider or git name.
pub fn preselected(r: &EnvScanRow) -> bool {
    r.blocked.is_none() && r.status != Status::Same && !replaces_global(r) && !r.from_repo
}

/// The empty state of a missing file.
pub fn not_found(file: &str) -> String {
    format!("No {file} file in this workspace.")
}

/// The empty state of a file with no entries.
pub fn no_entries(file: &str) -> String {
    format!("{file} has no NAME=value entries.")
}

/// The unreadable-lines note, when there are any.
pub fn problems_note(scan: &EnvScan) -> Option<String> {
    let n = scan.problems.len();
    (n > 0).then(|| {
        format!(
            "{n} line{} could not be read (line {}); fix them in the file to import them.",
            if n == 1 { "" } else { "s" },
            scan.problems.join(", ")
        )
    })
}

/// The slot badge of a row.
pub fn slot_badge(r: &EnvScanRow) -> String {
    if r.from_repo {
        return "this workspace (from the repository)".into();
    }
    match r.slot {
        Slot::GitHost => format!("git token \u{b7} {}", r.host.as_deref().unwrap_or("")),
        Slot::ProviderKey => "provider key".into(),
        Slot::Workspace => "this workspace".into(),
    }
}

/// The last-4 badge of a row, when it has one.
pub fn last4_badge(r: &EnvScanRow) -> Option<String> {
    r.last4
        .as_ref()
        .map(|l| format!("\u{2022}\u{2022}\u{2022}\u{2022}{l}"))
}

/// The status badge of a row: its blocked reason, or how it compares with the stored value.
pub fn state_badge(r: &EnvScanRow) -> (String, Tone) {
    if let Some(b) = &r.blocked {
        return (b.clone(), Tone::None);
    }
    let (t, tone) = match r.status {
        Status::New => ("new", Tone::Ok),
        Status::Same => ("already stored", Tone::None),
        Status::Replaces => ("replaces stored", Tone::Warn),
    };
    (t.into(), tone)
}

/// The "Replace my saved ..." box of a row that would overwrite a saved global key.
pub fn confirm_label(r: &EnvScanRow) -> Option<String> {
    (r.blocked.is_none() && replaces_global(r)).then(|| match r.slot {
        Slot::GitHost => format!("Replace my saved {} token", r.host.as_deref().unwrap_or("")),
        _ => format!("Replace my saved {} key", r.name),
    })
}

/// The note on a git-tracked file.
pub fn tracked_note(scan: &EnvScan) -> Option<String> {
    let f = &scan.file;
    scan.tracked.then(|| format!("Git tracks {f}, so it came with the repository: provider keys and git tokens in it are kept for this workspace only and never replace your saved keys. They are not ticked; tick only the ones you trust."))
}

/// The warning after the [`ROTATE_BADGE`] on a file git history ever held.
pub fn committed_note(scan: &EnvScan) -> Option<String> {
    let f = &scan.file;
    (scan.committed == Some(true)).then(|| format!("{f} is in this repository's git history. Removing it now does not remove it from history: after importing, rotate these secrets at their provider."))
}

/// The note on an already ignored file.
pub fn ignored_note(file: &str) -> String {
    format!("{file} is already git-ignored.")
}

/// The opt-in `.gitignore` box.
pub fn gitignore_label(file: &str) -> String {
    format!("Add {file} to .gitignore")
}

/// The opt-in blank box.
pub fn blank_label(file: &str) -> String {
    format!("Afterwards, blank the imported values in {file} (keeps NAME= placeholders)")
}

/// The collapsed temporary-write block's summary.
pub fn write_summary(file: &str) -> String {
    format!("Write {file} temporarily (for a tool that only reads the file)")
}

/// The temporary-write block's note.
pub fn write_note(file: &str) -> String {
    format!(
        "Writes this workspace's own secrets back into {file} for a limited time. They are blanked again when the timer ends, when LUCID quits normally, or at the next LUCID start after a crash. Refused in a folder a cloud client syncs (OneDrive, Dropbox, iCloud, Google Drive, Box) and unless {file} is git-ignored. Agent sessions do not need this: they already receive the secrets as environment variables."
    )
}

/// The toast for an import, by counts and names only.
pub fn import_summary(r: &EnvImportResult) -> Summary {
    let n = r.imported.len();
    let mut parts = vec![format!(
        "{n} secret{} moved into the vault{}.",
        if n == 1 { "" } else { "s" },
        if n > 0 {
            format!(": {}", r.imported.join(", "))
        } else {
            String::new()
        }
    )];
    if !r.skipped.is_empty() {
        let s: Vec<String> = r
            .skipped
            .iter()
            .map(|(n, why)| format!("{n} ({why})"))
            .collect();
        parts.push(format!("Skipped {}.", s.join(", ")));
    }
    if r.blanked {
        parts.push("The file now keeps NAME= placeholders only.".into());
    }
    if r.gitignored {
        parts.push("Added to .gitignore.".into());
    }
    if let Some(p) = &r.file_problem {
        parts.push(if n > 0 {
            format!("They are in the vault, but {p}.")
        } else {
            format!("{p}.")
        });
    }
    if n > 0 {
        parts.push("New agent sessions in this workspace receive them; restart a running one to pick them up now.".into());
    }
    let title = match (n, &r.file_problem) {
        (0, _) => "Nothing imported",
        (_, Some(_)) => "Imported from .env, file not updated",
        _ => "Imported from .env",
    };
    let tone = if n > 0 && r.file_problem.is_none() {
        Tone::Ok
    } else {
        Tone::Warn
    };
    Summary {
        title,
        desc: parts.join(" "),
        tone,
    }
}

/// The scan failure line.
pub fn scan_error(e: &str) -> String {
    format!("Could not read the .env file: {e}")
}

/// The "Import refused" toast body.
pub fn refused_desc(e: &str) -> String {
    format!("{e}. Nothing in the file was changed.")
}

/// The "Secrets written to the file" toast body; `until` is shown as [`clock_time`].
pub fn written_desc(names: usize, path: &str, until_ms: f64) -> String {
    format!(
        "{names} name{} written into {path} until {}. They are blanked again after that.",
        if names == 1 { "" } else { "s" },
        clock_time(until_ms)
    )
}

/// The one-time offer toast body.
pub fn offer_desc(n: usize) -> String {
    format!(
        "{n} secret{} in it can move into the encrypted vault, so the file no longer has to hold {}.",
        if n == 1 { "" } else { "s" },
        if n == 1 { "it" } else { "them" }
    )
}

/// A time of day as en-US `toLocaleTimeString` prints it (`3:04:05 PM`), in UTC.
pub fn clock_time(ms: f64) -> String {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return "Invalid Date".into();
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "finite and range-checked"
    )]
    let secs = (ms / 1000.0).floor() as i64;
    let day = secs.rem_euclid(86_400);
    let (h, m, s) = (day / 3600, day % 3600 / 60, day % 60);
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    format!("{h12}:{m:02}:{s:02} {}", if h < 12 { "AM" } else { "PM" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock() {
        assert_eq!(clock_time(0.0), "12:00:00 AM");
        assert_eq!(clock_time(13.0 * 3600e3 + 4.0 * 60e3 + 5e3), "1:04:05 PM");
        assert_eq!(clock_time(f64::NAN), "Invalid Date");
    }
}
