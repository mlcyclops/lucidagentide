// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/port_guard.ts` (P-PORTGUARD.1, ADR-0305): the engine port handshake, pure core.
//! Only a `/api/health` body echoing this launch's nonce counts as "our engine is up"; anything else
//! is classified, attributed by the owner probe, and reported in a copy/paste incident block.

use serde_json::Value;

use super::js;
use super::{CommandSpec, powershell_exe};

/// What one `/api/health` observation says about the port (`port_guard.ts:31`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HealthVerdict {
    /// The body carries the nonce only our spawned child knows.
    Ours,
    /// A 200 without our identity (no or null nonce, or an unrecognizable body).
    ForeignMissingNonce,
    /// A nonce that is not ours (impersonation or a stale sibling launch).
    ForeignWrongNonce,
    /// No successful HTTP response yet.
    NotReady,
}

impl HealthVerdict {
    /// The TypeScript string form, as printed in the incident block.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ours => "ours",
            Self::ForeignMissingNonce => "foreign-missing-nonce",
            Self::ForeignWrongNonce => "foreign-wrong-nonce",
            Self::NotReady => "not-ready",
        }
    }
}

/// The body `main.ts` hands `healthVerdict`: the parsed JSON, or the raw text as a string when it does
/// not parse (`desktop/main.ts:361,` :596).
pub fn health_body(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

/// Classify one health poll (`healthVerdict`, `port_guard.ts:42`). `ok_body` is the parsed body of an
/// ok (2xx) response, None when there was no successful response (TS `httpOk` false). Fail-closed: a 200 whose body is not
/// an object with `ok === true` is foreign, never "not ready".
pub fn health_verdict(expected_nonce: &str, ok_body: Option<&Value>) -> HealthVerdict {
    let Some(body) = ok_body else {
        return HealthVerdict::NotReady;
    };
    let Some(obj) = body.as_object() else {
        return HealthVerdict::ForeignMissingNonce;
    };
    if obj.get("ok") != Some(&Value::Bool(true)) {
        return HealthVerdict::ForeignMissingNonce;
    }
    match obj.get("nonce") {
        None | Some(Value::Null) => HealthVerdict::ForeignMissingNonce,
        Some(Value::String(n)) if n == expected_nonce => HealthVerdict::Ours,
        Some(_) => HealthVerdict::ForeignWrongNonce,
    }
}

/// Best-effort attribution of the process listening on the port (`port_guard.ts:57`). Pids are JS
/// numbers: the Windows probe accepts any JSON number, so they stay `f64` here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SquatterInfo {
    /// Process id.
    pub pid: Option<f64>,
    /// Process name.
    pub name: Option<String>,
    /// Start time as the OS printed it (POSIX `lstart`) or ISO (Windows).
    pub started_at: Option<String>,
    /// Command line, else image path.
    pub command: Option<String>,
    /// The listener's parent pid (P-PORTGUARD.4).
    pub parent_pid: Option<f64>,
}

/// Inputs of the incident block (`port_guard.ts:67`).
#[derive(Debug, Clone)]
pub struct PortIncidentInput {
    /// The engine port.
    pub port: u16,
    /// Product name of this build.
    pub product_name: String,
    /// App version.
    pub app_version: String,
    /// `process.platform` string.
    pub platform: String,
    /// What should have been listening.
    pub engine_description: String,
    /// The verdict that raised the incident.
    pub verdict: HealthVerdict,
    /// The owner probe result; None means attribution failed.
    pub observed: Option<SquatterInfo>,
}

/// The copy/paste incident block (`formatPortIncident`, `port_guard.ts:86`).
pub fn format_port_incident(i: &PortIncidentInput) -> String {
    let mut lines = vec![
        "### LUCID port incident report (ADR-0305 engine handshake)".to_owned(),
        String::new(),
        format!("- Product: {} {}", i.product_name, i.app_version),
        format!("- Platform: {}", i.platform),
        format!("- Port: {}", i.port),
        format!("- Expected engine: {}", i.engine_description),
        format!("- Health-nonce verdict: {}", i.verdict.as_str()),
    ];
    lines.extend(format_squatter(i.observed.as_ref()));
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The "who holds the port" lines (`formatSquatter`, `port_guard.ts:106`).
pub fn format_squatter(observed: Option<&SquatterInfo>) -> Vec<String> {
    let Some(o) = observed else {
        return vec![
            "- Observed listener: process attribution FAILED (the owner probe returned nothing usable). Something is answering this port, but the listening process could not be identified."
                .to_owned(),
        ];
    };
    let or_unknown = |v: Option<&str>| v.unwrap_or("unknown").to_owned();
    vec![
        "- Observed listener:".to_owned(),
        format!("  - Name: {}", or_unknown(o.name.as_deref())),
        format!(
            "  - PID: {}",
            o.pid.map_or_else(|| "unknown".to_owned(), js::fmt_num)
        ),
        format!("  - Started: {}", or_unknown(o.started_at.as_deref())),
        format!("  - Command: {}", or_unknown(o.command.as_deref())),
    ]
}

/// The command that names the LISTENING owner of `port` (`ownerProbeSpec`, `port_guard.ts:130`); None on
/// a platform with no probe. `system_root` is the `SystemRoot` env value (Windows only).
pub fn owner_probe_spec(
    platform: &str,
    port: u16,
    system_root: Option<&str>,
) -> Option<CommandSpec> {
    match platform {
        "win32" => {
            let script = format!(
                "$c = Get-NetTCPConnection -State Listen -LocalPort {port} -ErrorAction SilentlyContinue | Select-Object -First 1; \
if ($c) {{ $p = Get-Process -Id $c.OwningProcess -ErrorAction SilentlyContinue; \
$w = Get-CimInstance Win32_Process -Filter \"ProcessId=$($c.OwningProcess)\" -ErrorAction SilentlyContinue; \
if ($p) {{ [pscustomobject]@{{ Id = $p.Id; ProcessName = $p.ProcessName; StartTime = $p.StartTime; Path = $p.Path; CommandLine = $w.CommandLine; ParentProcessId = $w.ParentProcessId }} | ConvertTo-Json }} }}"
            );
            Some(CommandSpec::new(
                powershell_exe(system_root),
                vec!["-NoProfile".into(), "-Command".into(), script],
            ))
        }
        "darwin" | "linux" => {
            let script = format!(
                "pid=\"$(lsof -tnP -iTCP:{port} -sTCP:LISTEN 2>/dev/null | head -n 1)\" && [ -n \"$pid\" ] && ps -p \"$pid\" -o pid=,ppid=,lstart=,command="
            );
            Some(CommandSpec::new("sh", vec!["-c".into(), script]))
        }
        _ => None,
    }
}

/// Parse the owner probe's stdout (`parseOwnerProbe`, `port_guard.ts:162`). Garbage is None.
pub fn parse_owner_probe(platform: &str, stdout: &str) -> Option<SquatterInfo> {
    let text = js::trim(stdout);
    if text.is_empty() {
        return None;
    }
    match platform {
        "win32" => parse_windows_probe(text),
        "darwin" | "linux" => parse_posix_probe(text),
        _ => None,
    }
}

/// `"/Date(<ms>)/"` (PowerShell 5.1) to ISO; other strings as is (`port_guard.ts:172`). `Err` where JS
/// `toISOString` throws (the caller then treats the whole probe as failed, as `main.ts`'s catch does).
fn normalize_windows_timestamp(value: Option<&Value>) -> Result<Option<String>, ()> {
    let Some(Value::String(s)) = value else {
        return Ok(None);
    };
    if s.is_empty() {
        return Ok(None);
    }
    for (at, _) in s.match_indices("/Date(") {
        let rest = &s[at + "/Date(".len()..];
        let digits_from = usize::from(rest.starts_with('-'));
        let n = rest[digits_from..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        if n > 0 && rest[digits_from + n..].starts_with(")/") {
            let ms = js::number(&rest[..digits_from + n]);
            if !ms.is_finite() {
                return Ok(None);
            }
            return js::iso_from_ms(ms).map(Some).ok_or(());
        }
    }
    Ok(Some(s.clone()))
}

fn non_empty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_windows_probe(text: &str) -> Option<SquatterInfo> {
    let parsed: Value = serde_json::from_str(text).ok()?;
    let record = match &parsed {
        Value::Array(a) => a.first()?,
        v => v,
    };
    let r = record.as_object()?;
    let pid = r.get("Id").and_then(Value::as_f64)?;
    let started_at = normalize_windows_timestamp(r.get("StartTime")).ok()?;
    Some(SquatterInfo {
        pid: Some(pid),
        name: r
            .get("ProcessName")
            .and_then(Value::as_str)
            .map(str::to_owned),
        started_at,
        command: non_empty_str(r.get("CommandLine")).or_else(|| non_empty_str(r.get("Path"))),
        parent_pid: r.get("ParentProcessId").and_then(Value::as_f64),
    })
}

/// `s` split as `(token, rest after the whitespace that follows it)`; None when `s` does not start
/// with a non-whitespace token followed by whitespace.
pub(crate) fn token(s: &str) -> Option<(&str, &str)> {
    let end = s.find(js::is_ws)?;
    if end == 0 {
        return None;
    }
    Some((&s[..end], s[end..].trim_start_matches(js::is_ws)))
}

/// A regex `(\S.*)$` tail: `.` never matches a line terminator, so one anywhere fails the match.
pub(crate) fn dot_tail(s: &str) -> Option<&str> {
    let ok = !s.is_empty() && !s.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
    ok.then_some(s)
}

pub(crate) fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The last `/`- or `\`-separated piece (`split(/[\\/]/).pop()`), possibly empty.
pub(crate) fn base_name(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

/// `POSIX_PS_LINE` (`port_guard.ts:212`) on the first line of the probe output.
fn parse_posix_probe(text: &str) -> Option<SquatterInfo> {
    let line = text
        .split('\n')
        .next()
        .unwrap_or_default()
        .trim_start_matches(js::is_ws);
    let (pid, rest) = token(line)?;
    let (parent, rest) = token(rest)?;
    if !all_digits(pid) || !all_digits(parent) {
        return None;
    }
    let mut lstart = Vec::with_capacity(5);
    let mut rest = rest;
    for _ in 0..5 {
        let (t, r) = token(rest)?;
        lstart.push(t);
        rest = r;
    }
    let command = js::trim(dot_tail(rest)?).to_owned();
    let first = command.split(js::is_ws).next().unwrap_or_default();
    let name = (!first.is_empty()).then(|| base_name(first).to_owned());
    let parent_pid = js::number(parent);
    Some(SquatterInfo {
        pid: Some(js::number(pid)),
        name,
        started_at: Some(lstart.join(" ")),
        command: Some(command),
        parent_pid: js::is_integer(parent_pid).then_some(parent_pid),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn squatter(v: &Value) -> Option<SquatterInfo> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(SquatterInfo {
            pid: o.get("pid").and_then(Value::as_f64),
            name: s("name"),
            started_at: s("startedAt"),
            command: s("command"),
            parent_pid: o.get("parentPid").and_then(Value::as_f64),
        })
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/engine/port_guard.json"
        ))
        .expect("fixture")
    }

    #[test]
    fn golden_health_verdicts() {
        for c in fixture()["health"].as_array().expect("cases") {
            let got = health_verdict(
                c["nonce"].as_str().expect("nonce"),
                (c["ok"] == true).then_some(&health_body(c["body"].as_str().expect("body"))),
            );
            assert_eq!(got.as_str(), c["verdict"], "{c}");
        }
    }

    #[test]
    fn golden_owner_probe() {
        let f = fixture();
        for c in f["ownerProbeSpec"].as_array().expect("cases") {
            let port = u16::try_from(c["port"].as_u64().expect("port")).expect("port");
            let got = owner_probe_spec(c["platform"].as_str().expect("p"), port, None);
            let want = c["spec"].as_object().map(|s| {
                CommandSpec::new(
                    s["cmd"].as_str().expect("cmd"),
                    serde_json::from_value(s["args"].clone()).expect("args"),
                )
            });
            assert_eq!(got, want, "{c}");
        }
        for c in f["parseOwnerProbe"].as_array().expect("cases") {
            let got = parse_owner_probe(
                c["platform"].as_str().expect("p"),
                c["stdout"].as_str().expect("s"),
            );
            assert_eq!(got, squatter(&c["info"]), "{c}");
        }
    }

    #[test]
    fn golden_incident_text() {
        let f = fixture();
        for c in f["formatSquatter"].as_array().expect("cases") {
            let want: Vec<String> = serde_json::from_value(c["lines"].clone()).expect("lines");
            assert_eq!(format_squatter(squatter(&c["observed"]).as_ref()), want);
        }
        for c in f["formatPortIncident"].as_array().expect("cases") {
            let i = &c["input"];
            let input = PortIncidentInput {
                port: u16::try_from(i["port"].as_u64().expect("port")).expect("port"),
                product_name: i["productName"].as_str().expect("p").into(),
                app_version: i["appVersion"].as_str().expect("v").into(),
                platform: i["platform"].as_str().expect("p").into(),
                engine_description: i["engineDescription"].as_str().expect("d").into(),
                verdict: [
                    HealthVerdict::Ours,
                    HealthVerdict::ForeignMissingNonce,
                    HealthVerdict::ForeignWrongNonce,
                    HealthVerdict::NotReady,
                ]
                .into_iter()
                .find(|v| i["verdict"] == v.as_str())
                .expect("verdict"),
                observed: squatter(&i["observed"]),
            };
            assert_eq!(
                format_port_incident(&input),
                c["text"].as_str().expect("text")
            );
        }
    }
}
