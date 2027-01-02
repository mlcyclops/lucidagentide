// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The seam to the LUCID enterprise add-on's connectors (port of `desktop/addon_seam.ts`).
//!
//! Fail-honest: every failure mode (missing connector, bad exit, unparseable reply, timeout) returns
//! `ok: false` with the reason, never a fake pass. The TS async `runConnectorReply` is a blocking call here
//! (no async runtime in this crate).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::child;
use crate::exe_path::{is_executable, require_program};
use crate::jsnode::{host, host_platform, js_trim, slice_utf16};
use crate::repo_root::repo_asset;

/// The add-on checkout root: `LUCID_ADDON_DIR` when set and non-empty, else the documented sibling folder.
pub fn addon_dir() -> String {
    match std::env::var("LUCID_ADDON_DIR") {
        Ok(d) if !d.is_empty() => d,
        _ => repo_asset(&["..", "lucidagentIDEaddon"]),
    }
}

/// Whether a connector is installed (TS `ConnectorStatus`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorStatus {
    /// True when package.json and src/cli.ts exist.
    pub installed: bool,
    /// Connector directory, only when installed.
    pub dir: Option<String>,
    /// Human-readable status for the UI.
    pub note: String,
}

/// Probe for a named connector under `<addon>/connectors/<name>` (must carry package.json and src/cli.ts).
pub fn connector_status(name: &str) -> ConnectorStatus {
    connector_status_in(&addon_dir(), name)
}

fn connector_status_in(addon: &str, name: &str) -> ConnectorStatus {
    let dir = host::join(&[addon, "connectors", name]);
    let entry = host::join(&[&dir, "src", "cli.ts"]);
    if !Path::new(&host::join(&[&dir, "package.json"])).exists() || !Path::new(&entry).exists() {
        return ConnectorStatus {
            installed: false,
            dir: None,
            note: format!(
                "The {name} connector is part of the LUCID enterprise add-on (lucidagentIDEaddon/connectors/{name}). Install the add-on beside this checkout or set LUCID_ADDON_DIR."
            ),
        };
    }
    let note = format!("{name} connector installed ({dir})");
    ConnectorStatus {
        installed: true,
        dir: Some(dir),
        note,
    }
}

/// Outcome of a connector run (TS `ConnectorResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorResult {
    /// The run succeeded.
    pub ok: bool,
    /// Human-readable detail.
    pub detail: String,
    /// URL the connector reported, if any.
    pub url: Option<String>,
}

/// Outcome of a connector run plus its parsed JSON reply (TS `ConnectorReply`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorReply {
    /// The run succeeded.
    pub ok: bool,
    /// Human-readable detail.
    pub detail: String,
    /// The parsed one-line JSON object, None when the connector printed none.
    pub reply: Option<Map<String, Value>>,
}

struct Output {
    code: Option<i32>,
    /// The shell-style code of a signalled child (128 + signal), which is what Bun's async `exited` reports.
    shell_code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn fail(detail: String) -> ConnectorResult {
    ConnectorResult {
        ok: false,
        detail,
        url: None,
    }
}

/// The most a connector may print on one stream.
pub const MAX_CONNECTOR_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// How long past the deadline output already in a pipe is still collected.
const DRAIN_GRACE: Duration = Duration::from_millis(100);

/// Run `bun <dir>/src/cli.ts <verb> --file <artifact>` in `dir`, killed after `timeout`.
fn run_bun(
    dir: &str,
    verb: &str,
    artifact_file: &str,
    timeout: Duration,
) -> Result<Output, String> {
    // `vars()` panics on a non-Unicode entry; node decodes such an entry lossily. The child inherits the
    // real environment either way.
    let env: HashMap<String, String> = std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let bun =
        require_program("bun", &env, host_platform(), is_executable).map_err(|e| e.to_string())?;
    let mut command = Command::new(bun);
    command
        .args([
            &host::join(&[dir, "src", "cli.ts"]),
            verb,
            "--file",
            artifact_file,
        ])
        .current_dir(dir)
        // The app's own bearer for the Meeting Hub, which `desktop/meetings_hub.ts` keeps from every child too.
        .env_remove("LUCID_MEETING_HUB_TOKEN");
    let limits = child::Limits {
        stdin: None,
        timeout,
        max: MAX_CONNECTOR_OUTPUT_BYTES,
        grace: DRAIN_GRACE,
        hold: true,
        stderr: true,
        group: false,
    };
    let done = child::run(command, limits).map_err(|e| match e.kind() {
        ErrorKind::FileTooLarge => {
            format!("connector printed more than {MAX_CONNECTOR_OUTPUT_BYTES} bytes")
        }
        _ => e.to_string(),
    })?;
    let code = done.status.code();
    Ok(Output {
        code,
        shell_code: code.or_else(|| signal_of(done.status).map(|n| 128 + n)),
        stdout: child::text(done.stdout),
        stderr: child::text(done.stderr),
    })
}

#[cfg(unix)]
fn signal_of(s: std::process::ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&s)
}

#[cfg(not(unix))]
fn signal_of(_: std::process::ExitStatus) -> Option<i32> {
    None
}

fn code_text(code: Option<i32>) -> String {
    code.map_or("null".to_string(), |c| c.to_string())
}

fn cut(s: &str, n: usize) -> String {
    slice_utf16(s, n).to_string()
}

/// Dispatch an artifact file to an installed connector verb.
pub fn run_connector(
    name: &str,
    verb: &str,
    artifact_file: &str,
    timeout: Duration,
) -> ConnectorResult {
    run_connector_in(&addon_dir(), name, verb, artifact_file, timeout)
}

/// [`run_connector`] with the add-on at `addon`.
pub fn run_connector_in(
    addon: &str,
    name: &str,
    verb: &str,
    artifact_file: &str,
    timeout: Duration,
) -> ConnectorResult {
    let st = connector_status_in(addon, name);
    let Some(dir) = st.dir.filter(|_| st.installed) else {
        return fail(st.note);
    };
    let out = match run_bun(&dir, verb, artifact_file, timeout) {
        Ok(o) => o,
        Err(e) => return fail(e),
    };
    let (stdout, stderr) = (js_trim(&out.stdout), js_trim(&out.stderr));
    if out.code != Some(0) {
        let why = [stderr, stdout]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or_else(
                || format!("connector exited {}", code_text(out.code)),
                str::to_string,
            );
        return fail(cut(&why, 500));
    }
    let last_line = stdout.split('\n').next_back().unwrap_or("");
    let Ok(parsed) = serde_json::from_str::<Value>(last_line) else {
        return fail(format!(
            "connector reply was not JSON: {}",
            cut(last_line, 200)
        ));
    };
    if !matches!(parsed, Value::Object(_) | Value::Array(_)) {
        return fail("connector reply was not an object".to_string());
    }
    let ok = parsed.get("ok") == Some(&Value::Bool(true));
    let detail = match parsed.get("detail").and_then(Value::as_str) {
        Some(d) => d.to_string(),
        None if ok => "done".to_string(),
        None => "connector reported failure".to_string(),
    };
    ConnectorResult {
        ok,
        detail,
        url: parsed
            .get("url")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// [`run_connector`] for verbs whose reply carries more than `{ ok, detail }` (the kms destination verbs,
/// ADR-A044). A connector that fails closed exits 1 AND prints its one JSON line, so the line is parsed
/// whatever the exit code: ok is true only for exit 0 with `ok: true`.
pub fn run_connector_reply(
    name: &str,
    verb: &str,
    artifact_file: &str,
    timeout: Duration,
) -> ConnectorReply {
    let st = connector_status(name);
    let Some(dir) = st.dir.filter(|_| st.installed) else {
        return ConnectorReply {
            ok: false,
            detail: st.note,
            reply: None,
        };
    };
    // A relative LUCID_ADDON_DIR must not be re-resolved against the child's cwd.
    let dir = host::resolve(&[&dir]);
    let out = match run_bun(&dir, verb, artifact_file, timeout) {
        Ok(o) => o,
        Err(e) => {
            return ConnectorReply {
                ok: false,
                detail: e,
                reply: None,
            };
        }
    };
    let (stdout, stderr) = (js_trim(&out.stdout), js_trim(&out.stderr));
    let last_line = js_trim(stdout.split('\n').next_back().unwrap_or(""));
    let reply = match serde_json::from_str::<Value>(last_line) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    };
    let Some(reply) = reply else {
        let why = if out.shell_code == Some(0) {
            format!("connector reply was not JSON: {}", cut(last_line, 200))
        } else {
            [stderr, stdout]
                .into_iter()
                .find(|s| !s.is_empty())
                .map_or_else(
                    || format!("connector exited {}", code_text(out.shell_code)),
                    str::to_string,
                )
        };
        return ConnectorReply {
            ok: false,
            detail: cut(&why, 500),
            reply: None,
        };
    };
    let ok = out.shell_code == Some(0) && reply.get("ok") == Some(&Value::Bool(true));
    let detail = match reply.get("detail").and_then(Value::as_str) {
        Some(d) => d.to_string(),
        None if ok => "done".to_string(),
        None => format!(
            "connector reported failure (exit {})",
            code_text(out.shell_code)
        ),
    };
    ConnectorReply {
        ok,
        detail: cut(&detail, 500),
        reply: Some(reply),
    }
}

/// A connector's declared version (package.json) for the UI/status endpoints.
pub fn connector_version(name: &str) -> Option<String> {
    let st = connector_status(name);
    let dir = st.dir.filter(|_| st.installed)?;
    let bytes = std::fs::read(host::join(&[&dir, "package.json"])).ok()?;
    let parsed: Value = serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()?;
    parsed.get("version")?.as_str().map(str::to_string)
}
