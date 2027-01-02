// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A plugin the user wanted running comes back at launch: the port of `desktop/plugins/intent.ts` (ADR-0546).
//!
//! The ledger records what the user wants, not the state of a process: one file per plugin in
//! `plugin-data/.running-intent`, beside the plugins' own data folders and in none of them. A successful start
//! writes it; a stop the user asked for and an uninstall remove it; a crash, a failed health check, the engine
//! ending and an update's stop keep it.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_skills::plugins::manifest::valid_id;
use serde_json::{Value, json};

use crate::log::log;

/// Waits before the second and third launch attempt: three tries in all, then the plugin waits for the user.
pub const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(20)];

/// Where the ledger lives, below the plugins data root.
pub fn run_intent_dir(plugin_data_root: &Path) -> PathBuf {
    plugin_data_root.join(".running-intent")
}

/// `isDevVersion` of `desktop/release_cleanup.ts`: `MAJOR.MINOR.PATCH-dev...`.
pub fn is_dev_version(version: &str) -> bool {
    let Some((numbers, pre)) = version.split_once('-') else {
        return false;
    };
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let mut parts = numbers.split('.');
    let three = parts.next().is_some_and(number)
        && parts.next().is_some_and(number)
        && parts.next().is_some_and(number)
        && parts.next().is_none();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
    three && pre.starts_with("dev") && pre.bytes().all(word)
}

fn write_record(dir: &Path, file: &Path, text: &str) -> std::io::Result<()> {
    let mut folders = std::fs::DirBuilder::new();
    folders.recursive(true);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        folders.mode(0o700);
        open.mode(0o600);
    }
    folders.create(dir)?;
    open.open(file)?.write_all(text.as_bytes())?;
    // The create mode does not apply to a file that already existed.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Record that `id` should be running, with the app version that recorded it. A failed write costs only the next
/// launch's restart.
pub fn set_run_intent(id: &str, dir: &Path, app_version: &str) {
    if !valid_id(id) {
        return;
    }
    let at = format!("{:.3}", jiff::Timestamp::now());
    let text = format!("{}\n", json!({ "at": at, "appVersion": app_version }));
    if let Err(e) = write_record(dir, &dir.join(id), &text) {
        log(format_args!(
            "[plugins] {id}: could not record that it should run at the next launch: {e}"
        ));
    }
}

/// Forget that `id` should be running.
pub fn clear_run_intent(id: &str, dir: &Path) {
    if !valid_id(id) {
        return;
    }
    match std::fs::remove_file(dir.join(id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => log(format_args!(
            "[plugins] {id}: could not clear its run-at-launch record: {e}"
        )),
        _ => {}
    }
}

/// Every plugin id with a recorded intent, sorted; anything else in the folder is ignored.
pub fn read_run_intents(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| valid_id(n))
        .collect();
    ids.sort();
    ids
}

/// The app version that recorded `id`'s intent, or `None` for a record without one (or an unreadable one):
/// autostart takes that as written by a development build.
pub fn read_run_intent_version(id: &str, dir: &Path) -> Option<String> {
    if !valid_id(id) {
        return None;
    }
    let bytes = std::fs::read(dir.join(id)).ok()?;
    let record: Value = serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()?;
    record.get("appVersion")?.as_str().map(str::to_owned)
}

/// How one recorded plugin came back.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct AutostartOutcome {
    /// The plugin.
    pub id: String,
    /// It runs.
    pub ok: bool,
    /// How often it was tried.
    pub attempts: u32,
    /// Why not, when not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What [`autostart_plugins`] needs from its host.
pub trait Autostart {
    /// The recorded intents right now (read again before every retry, so a user's stop meanwhile cancels it).
    fn intents(&self) -> Vec<String>;
    /// Whether the plugin has a package.
    fn installed(&self, id: &str) -> bool;
    /// This build's version.
    fn app_version(&self) -> &str;
    /// The version that recorded `id`'s intent.
    fn written_by(&self, id: &str) -> Option<String>;
    /// Why the installed files of `id` cannot be trusted, or `None` when every file matches. The host records the
    /// security event.
    fn integrity_problem(&self, id: &str) -> impl Future<Output = Option<String>> + Send;
    /// Starts it.
    fn start(&self, id: &str) -> impl Future<Output = Result<(), String>> + Send;
    /// Drops the intent.
    fn forget(&self, id: &str);
    /// Waits.
    fn sleep(&self, wait: Duration) -> impl Future<Output = ()> + Send;
    /// Says a line.
    fn log(&self, line: &str);
}

/// Bring back every plugin the user left running, once per launch. Starts run one at a time; a plugin that fails
/// is tried again after each delay, in rounds, so one never holds up the others. The intent stays after the last
/// failure.
pub async fn autostart_plugins<D: Autostart + Sync>(
    deps: &D,
    delays: &[Duration],
) -> Vec<AutostartOutcome> {
    let (start, missing): (Vec<String>, Vec<String>) = deps
        .intents()
        .into_iter()
        .partition(|id| deps.installed(id));
    // A plugin removed behind the app's back: skipped quietly, so a later install of that id waits for the user.
    for id in &missing {
        deps.forget(id);
    }
    let release = !is_dev_version(deps.app_version());
    let mut pending = Vec::new();
    for id in &start {
        let by = deps.written_by(id);
        // A development build may have left a plugin a release would not install: the user starts it once by hand.
        if release && by.as_deref().is_none_or(is_dev_version) {
            deps.forget(id);
            deps.log(&format!(
                "[plugins] {id} was left running by a development build ({}); not starting it on {}. Start it from the Plugins drawer.",
                by.as_deref().unwrap_or("unknown version"),
                deps.app_version()
            ));
            continue;
        }
        if let Some(problem) = deps.integrity_problem(id).await {
            deps.forget(id);
            deps.log(&format!(
                "[plugins] {id} was not started: its installed files fail the hash check ({problem}). Reinstall it."
            ));
            continue;
        }
        pending.push(id.clone());
    }
    let mut outcomes = HashMap::new();
    let mut attempt = 1_u32;
    let mut delays_left = delays.iter();
    while !pending.is_empty() {
        let delay = delays_left.next().copied();
        let mut failed = Vec::new();
        for id in pending {
            let error = deps.start(&id).await.err();
            match &error {
                None => deps.log(&format!(
                    "[plugins] {id} is running again (it was running when LUCID last closed)"
                )),
                Some(error) if delay.is_none() => deps.log(&format!(
                    "[plugins] {id} did not come back after {attempt} attempts: {error}. Start it from the Plugins drawer."
                )),
                Some(error) => {
                    deps.log(&format!(
                        "[plugins] {id} did not come back (attempt {attempt} of {}): {error}",
                        delays.len() + 1
                    ));
                    failed.push(id.clone());
                }
            }
            let outcome = AutostartOutcome {
                id: id.clone(),
                ok: error.is_none(),
                attempts: attempt,
                error,
            };
            outcomes.insert(id, outcome);
        }
        let Some(delay) = delay.filter(|_| !failed.is_empty()) else {
            break;
        };
        deps.sleep(delay).await;
        // The user stopped or uninstalled it meanwhile: leave it alone.
        let still: HashSet<String> = deps.intents().into_iter().collect();
        failed.retain(|id| still.contains(id));
        pending = failed;
        attempt += 1;
    }
    start.iter().filter_map(|id| outcomes.remove(id)).collect()
}
