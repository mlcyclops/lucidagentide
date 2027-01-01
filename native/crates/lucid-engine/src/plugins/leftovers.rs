// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What an engine that ended without stopping its plugins left running, on Linux and macOS. On Windows the
//! plugins' jobs end with the engine.
//!
//! Each started plugin gets a record in `plugin-data/.running-processes`: which engine started it, its process
//! and that process's start, and the hash of the host token it was given. A later engine ends only what it can
//! prove is the plugin's, and no more than its own stop would: the recorded process itself (pid and start match),
//! the group that process still leads, and, once it is gone, on Linux the members of that group whose environment
//! holds the recorded token. Records of an engine that still runs are left alone.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::leftover_reaper::{
    ProcRow, ProcessOps as _, QUERY_LIMIT, StopFate, SystemProcesses, stop_processes,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::log::log;

/// The variable that holds a launch's host token.
pub(super) const TOKEN_ENV: &str = "LUCID_PLUGIN_HOST_TOKEN";

/// What tells one process from every other one of its pid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Identity {
    pid: u32,
    /// Epoch milliseconds, as the process list has it.
    started: Option<f64>,
    /// Clock ticks since boot, with the boot they count from. Linux only.
    ticks: Option<u64>,
    boot: Option<String>,
}

impl Identity {
    fn of(row: &ProcRow) -> Self {
        Self {
            pid: row.pid,
            started: row.started_at,
            ticks: row.start_ticks,
            boot: lucid_base::processes::boot_id(),
        }
    }

    /// Whether `row` is the process this names. Unknown starts prove nothing.
    fn names(&self, row: &ProcRow, boot: Option<&str>) -> bool {
        if row.pid != self.pid {
            return false;
        }
        match (self.ticks, row.start_ticks) {
            (Some(then), Some(now)) => then == now && self.boot.as_deref() == boot,
            _ => self.started.is_some() && self.started == row.started_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    plugin: String,
    engine: Identity,
    process: Identity,
    /// SHA-256 of the host token, lowercase hex. Never the token.
    token: String,
}

fn folder(plugin_data_root: &Path) -> PathBuf {
    plugin_data_root.join(".running-processes")
}

fn hash(token: &[u8]) -> String {
    format!("{:x}", Sha256::digest(token))
}

fn row_of(ops: &mut SystemProcesses, pid: u32) -> Option<ProcRow> {
    let rows = ops.list(std::num::NonZeroU32::new(pid), QUERY_LIMIT).ok()?;
    rows.into_iter().find(|r| r.pid == pid)
}

/// Where this engine's record of the process `pid` is.
pub(super) fn record_path(plugin_data_root: &Path, pid: u32) -> PathBuf {
    folder(plugin_data_root).join(format!("{}-{pid}.json", std::process::id()))
}

/// Writes down that this engine started `pid` for `plugin`, on Linux and macOS.
pub(super) fn remember(plugin_data_root: &Path, plugin: &str, pid: u32, token: &str) {
    if cfg!(windows) {
        return;
    }
    let mut ops = SystemProcesses::new();
    let mut row = |pid| row_of(&mut ops, pid);
    // A process that has ended and been reaped needs no record.
    let (Some(engine), Some(process)) = (row(std::process::id()), row(pid)) else {
        return;
    };
    let record = Record {
        plugin: plugin.to_owned(),
        engine: Identity::of(&engine),
        process: Identity::of(&process),
        token: hash(token.as_bytes()),
    };
    let written = std::fs::create_dir_all(folder(plugin_data_root)).and_then(|()| {
        let text = serde_json::to_vec(&record).unwrap_or_default();
        lucid_base::atomic_file::write_atomic(&record_path(plugin_data_root, pid), &text).map(drop)
    });
    if let Err(e) = written {
        log(format_args!(
            "[plugins] {plugin}: could not write down its process: {e}"
        ));
    }
}

/// The plugin and what it started have ended.
pub(super) fn forget(record: &Path) {
    // One that stays names a process that is gone, and the next sweep removes it.
    let _ = std::fs::remove_file(record);
}

/// Whether the environment of `pid` holds the token with the hash `token`.
#[cfg(target_os = "linux")]
fn holds_token(pid: u32, token: &str) -> bool {
    let Ok(environ) = std::fs::read(format!("/proc/{pid}/environ")) else {
        return false;
    };
    let prefix = format!("{TOKEN_ENV}=");
    environ
        .split(|b| *b == 0)
        .filter_map(|e| e.strip_prefix(prefix.as_bytes()))
        .any(|value| hash(value) == token)
}

/// macOS shows no other process's environment here: only the recorded process and its group are proven.
#[cfg(not(target_os = "linux"))]
fn holds_token(_pid: u32, _token: &str) -> bool {
    false
}

#[cfg(unix)]
fn group_of(pid: u32) -> Option<u32> {
    let pid = i32::try_from(pid).ok().filter(|p| *p > 0)?;
    // SAFETY: getpgid takes no pointers. 0 would mean this process, so it is refused above.
    let group = unsafe { libc::getpgid(pid) };
    u32::try_from(group).ok()
}

#[cfg(not(unix))]
fn group_of(_pid: u32) -> Option<u32> {
    None
}

/// The processes of `rows` that `record` proves to be its plugin's.
fn proven(rows: &[ProcRow], record: &Record) -> Vec<ProcRow> {
    let boot = lucid_base::processes::boot_id();
    // While the recorded process lives, the group of its pid is the one it was started to lead.
    let leads = rows
        .iter()
        .any(|r| record.process.names(r, boot.as_deref()));
    // Once it is gone the group's id alone proves nothing: another program may lead a group of that number by now.
    let member = |pid| {
        group_of(pid) == Some(record.process.pid) && (leads || holds_token(pid, &record.token))
    };
    rows.iter()
        .filter(|r| r.pid > 4 && r.pid != std::process::id())
        .filter(|r| record.process.names(r, boot.as_deref()) || member(r.pid))
        .cloned()
        .collect()
}

/// Ends what engines that have ended left running, and drops their records. Blocks for as long as a process
/// takes to end.
pub(super) fn sweep(plugin_data_root: &Path) {
    if cfg!(windows) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder(plugin_data_root)) else {
        return;
    };
    let mut ops = SystemProcesses::new();
    for file in entries.filter_map(|e| Some(e.ok()?.path())) {
        if file.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let read = std::fs::read(&file).ok();
        let Some(record) = read.and_then(|b| serde_json::from_slice::<Record>(&b).ok()) else {
            continue;
        };
        // Could not look: everything stays as it is.
        let Ok(rows) = ops.list(None, QUERY_LIMIT) else {
            return;
        };
        let boot = lucid_base::processes::boot_id();
        if rows.iter().any(|r| record.engine.names(r, boot.as_deref())) {
            continue;
        }
        let left = proven(&rows, &record);
        if left.is_empty() {
            forget(&file);
            continue;
        }
        log(format_args!(
            "[plugins] {}: ending {} process(es) an earlier engine left running",
            record.plugin,
            left.len()
        ));
        let platform = lucid_cli::sandbox::host_platform();
        let end = ops.now() + Duration::from_secs(10);
        let fates = stop_processes(&mut ops, &left, platform, None, end);
        if fates.iter().all(|(_, fate)| *fate == StopFate::Stopped) {
            forget(&file);
        }
    }
}
