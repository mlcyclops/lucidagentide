// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Two small groups of the owner table: `build-info`, `/api/build-info` as `desktop/dev.ts` over `build_flavor.ts`, and
//! `release-notice`, `/api/release-cleanup` and its `ack` as `desktop/release_cleanup.ts`.
//!
//! The cleanup itself runs at each start of the TypeScript engine, which writes the report. Here it is read, and marked
//! as seen. Both programs replace the file whole.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::write_atomic;
use lucid_base::build_capabilities::build_capabilities;
use lucid_base::build_flavor::{
    BuildRuntimeInfo, build_info_view, flavor_info, resolve_build_flavor,
};
use lucid_base::crash_dumps::reported_crash_dump_dir;
use lucid_base::version::APP_VERSION;
use serde_json::{Map, Value, json};

use crate::local::{Asked, Local, Outcome, truthy};
use crate::log::log;
use crate::usage::Config;
use crate::workspace::settings_file;

/// The group `build-info`. Nothing of what it says changes while this program runs.
#[derive(Debug)]
pub struct BuildInfo(Value);

/// `process.platform`.
const PLATFORM: &str = if cfg!(windows) {
    "win32"
} else if cfg!(target_os = "macos") {
    "darwin"
} else {
    "linux"
};

impl BuildInfo {
    /// What the front door on `port` says of itself. `env` reads a variable of this program's environment.
    #[must_use]
    pub fn new(group: &Config, port: u16, env: impl Fn(&str) -> Option<OsString>) -> Self {
        let text = |name| env(name).map(|v| v.to_string_lossy().into_owned());
        let info = flavor_info(resolve_build_flavor(Some(&group.env), None));
        // The port a busy start moved off, which the app names to the engine.
        let rolled = text("LUCID_IDENTITY_PORT")
            .and_then(|said| said.trim().parse::<u16>().ok())
            .filter(|said| *said != 0 && *said != port);
        let holder = text("LUCID_PORT_ROLL_HOLDER").unwrap_or_default();
        let holder: Vec<u16> = holder.encode_utf16().take(200).collect();
        let settings = text("LUCID_GUI_SETTINGS_FILE")
            .filter(|named| !named.is_empty())
            .unwrap_or_else(|| {
                let file = settings_file(&group.home, &group.folder, &env);
                file.to_string_lossy().into_owned()
            });
        let personal = text("LUCID_PERSONAL_DIR")
            .filter(|named| !named.is_empty())
            .unwrap_or_else(|| group.home.join(".omp").to_string_lossy().into_owned());
        let view = build_info_view(
            info,
            &BuildRuntimeInfo {
                version: APP_VERSION.to_owned(),
                port,
                data_root: text("LUCID_DATA_ROOT").unwrap_or_default(),
                crash_dump_dir: Some(reported_crash_dump_dir(
                    text("LUCID_CRASH_DUMP_DIR").as_deref(),
                )),
                settings_file: settings,
                personal_dir: personal,
                platform: PLATFORM.to_owned(),
                port_rolled_from: rolled,
                port_roll_holder: rolled.map(|_| String::from_utf16_lossy(&holder)),
                capabilities: Some(build_capabilities().to_vec()),
            },
        );
        let capabilities: Vec<&str> = view.capabilities.iter().map(|c| c.as_str()).collect();
        Self(json!({
            "flavor": view.flavor.as_str(),
            "creatorBuild": view.creator_build,
            "appId": view.app_id,
            "productName": view.product_name,
            "displayName": view.display_name,
            "version": view.version,
            "defaultPort": view.default_port,
            "port": view.port,
            "authProtocol": view.auth_protocol,
            "dataRoot": view.data_root,
            "crashDumpDir": view.crash_dump_dir,
            "settingsFile": view.settings_file,
            "personalDir": view.personal_dir,
            "vaultScope": view.vault_scope.as_str(),
            "features": {
                "creatorMode": view.features.creator_mode,
                "integrationRegistry": view.features.integration_registry,
                "localMonitoring": view.features.local_monitoring,
                "cpuGpuOdometer": view.features.cpu_gpu_odometer,
                "creatorLibrary": view.features.creator_library,
            },
            "platform": view.platform,
            "portRolledFrom": view.port_rolled_from,
            "portRollHolder": view.port_roll_holder,
            "capabilities": capabilities,
        }))
    }
}

impl Local for BuildInfo {
    fn group(&self) -> &'static str {
        "build-info"
    }

    fn answer(&self, _asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        Outcome::data(&self.0)
    }
}

/// The group `release-notice`.
#[derive(Debug)]
pub struct ReleaseNotice {
    report: PathBuf,
}

/// The report of the last cleanup, when it has something to say that the user has not seen.
fn pending(report: &Path) -> Option<Value> {
    let said = read(report)?;
    let list = |name| said.get(name).and_then(Value::as_array);
    let (removed, ignored) = (list("removed")?, list("envIgnored")?);
    let seen = said.get("ackedAt").is_some_and(|v| truthy(Some(v)));
    let quiet = seen || removed.is_empty() && ignored.is_empty();
    (!quiet).then_some(said)
}

fn read(report: &Path) -> Option<Value> {
    serde_json::from_str(&String::from_utf8_lossy(&fs::read(report).ok()?)).ok()
}

/// `{ ...report, ackedAt }`, for what is an object to JavaScript.
fn seen(report: Value, at: String) -> Option<Value> {
    let mut fields: Map<String, Value> = match report {
        Value::Object(fields) => fields,
        Value::Array(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => return None,
    };
    fields.insert("ackedAt".to_owned(), Value::String(at));
    Some(Value::Object(fields))
}

/// Marks the report as seen. False when there is none.
fn acknowledge(report: &Path) -> std::io::Result<bool> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let at = crate::usage::js::iso(i64::try_from(since.as_millis()).unwrap_or(i64::MAX));
    let Some(marked) = read(report).and_then(|said| seen(said, at)) else {
        return Ok(false);
    };
    let text = serde_json::to_string_pretty(&marked).map_err(std::io::Error::other)?;
    write_atomic(report, text.as_bytes())?;
    Ok(true)
}

impl ReleaseNotice {
    /// The report in the data root of `group`.
    #[must_use]
    pub fn new(group: &Config) -> Self {
        let root = group.env.get("LUCID_DATA_ROOT").filter(|v| !v.is_empty());
        let root = root.map_or_else(|| group.home.join(".omp"), |v| group.folder.join(v));
        Self {
            report: root.join("release-cleanup.json"),
        }
    }
}

impl Local for ReleaseNotice {
    fn group(&self) -> &'static str {
        "release-notice"
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        if asked.path == "/api/release-cleanup" {
            return Outcome::data(&pending(&self.report));
        }
        match acknowledge(&self.report) {
            Ok(marked) => Outcome::data(&marked),
            Err(e) => {
                log(format_args!("the release notice cannot be marked: {e}"));
                Outcome::json(&json!({ "ok": false, "error": "internal error" }))
            }
        }
    }
}

#[cfg(test)]
mod tests;
