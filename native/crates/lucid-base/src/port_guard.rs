// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine port handshake and squatter forensics (port of `desktop/port_guard.ts`, ADR-0305).
//!
//! Fail-closed: "someone answered health" is NOT "my engine is up".

use std::collections::HashMap;
use std::fmt;
use std::hash::BuildHasher;

use serde_json::Value;

use crate::exe_path::powershell_exe;
use crate::jsnode::{is_js_space, js_trim};

/// What one /api/health observation tells us about the port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum HealthVerdict {
    /// The response carries the nonce only our spawned child can know.
    Ours,
    /// Something answered 200 without our identity.
    ForeignMissingNonce,
    /// A nonce was presented and it is not ours.
    ForeignWrongNonce,
    /// No successful HTTP response yet; keep polling.
    NotReady,
}

impl HealthVerdict {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            HealthVerdict::Ours => "ours",
            HealthVerdict::ForeignMissingNonce => "foreign-missing-nonce",
            HealthVerdict::ForeignWrongNonce => "foreign-wrong-nonce",
            HealthVerdict::NotReady => "not-ready",
        }
    }
}

impl fmt::Display for HealthVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classify one health poll. `body` is deliberately a bare JSON value: a squatter controls its shape.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors the TS healthVerdict"
)]
pub fn health_verdict(expected_nonce: &str, http_ok: bool, body: Option<&Value>) -> HealthVerdict {
    if !http_ok {
        return HealthVerdict::NotReady;
    }
    let Some(Value::Object(obj)) = body else {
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

/// Best-effort attribution of the process squatting on the port. Every field is optional.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SquatterInfo {
    /// Listener pid.
    pub pid: Option<i64>,
    /// Process name.
    pub name: Option<String>,
    /// Start time as reported by the probe.
    pub started_at: Option<String>,
    /// Command line (or executable path).
    pub command: Option<String>,
    /// The listener's parent pid: a LUCID engine whose parent is still running belongs to another live
    /// instance and must never be offered for reaping.
    pub parent_pid: Option<i64>,
}

/// Input of [`format_port_incident`] (TS `PortIncidentInput`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortIncidentInput {
    /// The engine port.
    pub port: u16,
    /// Product name.
    pub product_name: String,
    /// App version.
    pub app_version: String,
    /// TS `process.platform` value.
    pub platform: String,
    /// What SHOULD have been listening.
    pub engine_description: String,
    /// Health-nonce verdict that raised the incident.
    pub verdict: HealthVerdict,
    /// None = the owner probe produced nothing usable; the block says so explicitly.
    pub observed: Option<SquatterInfo>,
}

/// The copy/paste incident block (markdown, trailing newline).
pub fn format_port_incident(i: &PortIncidentInput) -> String {
    let mut lines = vec![
        "### LUCID port incident report (ADR-0305 engine handshake)".to_string(),
        String::new(),
        format!("- Product: {} {}", i.product_name, i.app_version),
        format!("- Platform: {}", i.platform),
        format!("- Port: {}", i.port),
        format!("- Expected engine: {}", i.engine_description),
        format!("- Health-nonce verdict: {}", i.verdict),
    ];
    lines.extend(format_squatter(i.observed.as_ref()));
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The "who actually holds the port" lines.
pub fn format_squatter(observed: Option<&SquatterInfo>) -> Vec<String> {
    let Some(o) = observed else {
        return vec![
            "- Observed listener: process attribution FAILED (the owner probe returned nothing usable). Something is answering this port, but the listening process could not be identified."
                .to_string(),
        ];
    };
    let or_unknown = |v: Option<&str>| v.unwrap_or("unknown").to_string();
    vec![
        "- Observed listener:".to_string(),
        format!("  - Name: {}", or_unknown(o.name.as_deref())),
        format!(
            "  - PID: {}",
            o.pid.map_or("unknown".to_string(), |p| p.to_string())
        ),
        format!("  - Started: {}", or_unknown(o.started_at.as_deref())),
        format!("  - Command: {}", or_unknown(o.command.as_deref())),
    ]
}

/// A probe command as program plus argv (TS `{ cmd, args }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeSpec {
    /// Program to run.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
}

const WIN_PROBE: &str = concat!(
    "$c = Get-NetTCPConnection -State Listen -LocalPort @@PORT@@ -ErrorAction SilentlyContinue | Select-Object -First 1; ",
    "if ($c) { $p = Get-Process -Id $c.OwningProcess -ErrorAction SilentlyContinue; ",
    "$w = Get-CimInstance Win32_Process -Filter \"ProcessId=$($c.OwningProcess)\" -ErrorAction SilentlyContinue; ",
    "if ($p) { [pscustomobject]@{ Id = $p.Id; ProcessName = $p.ProcessName; StartTime = $p.StartTime; Path = $p.Path; CommandLine = $w.CommandLine; ParentProcessId = $w.ParentProcessId } | ConvertTo-Json } }",
);

const POSIX_PROBE: &str = concat!(
    "pid=\"$(lsof -tnP -iTCP:@@PORT@@ -sTCP:LISTEN 2>/dev/null | head -n 1)\" && ",
    "[ -n \"$pid\" ] && ps -p \"$pid\" -o pid=,ppid=,lstart=,command=",
);

/// The platform-specific command that resolves the LISTENING owner of `port`, as cmd + args (never a shell
/// string on win32). None for an unknown platform.
pub fn owner_probe_spec<S: BuildHasher>(
    platform: &str,
    port: u16,
    env: &HashMap<String, String, S>,
) -> Option<ProbeSpec> {
    let port = port.to_string();
    match platform {
        "win32" => Some(ProbeSpec {
            cmd: powershell_exe(env),
            args: vec![
                "-NoProfile".into(),
                "-Command".into(),
                WIN_PROBE.replace("@@PORT@@", &port),
            ],
        }),
        "darwin" | "linux" => Some(ProbeSpec {
            cmd: "sh".into(),
            args: vec!["-c".into(), POSIX_PROBE.replace("@@PORT@@", &port)],
        }),
        _ => None,
    }
}

/// Parse the stdout of the probe command back into [`SquatterInfo`]. Garbage in is None out.
pub fn parse_owner_probe(platform: &str, stdout: &str) -> Option<SquatterInfo> {
    let text = js_trim(stdout);
    if text.is_empty() {
        return None;
    }
    match platform {
        "win32" => parse_windows_probe(text),
        "darwin" | "linux" => parse_posix_probe(text),
        _ => None,
    }
}

fn as_i64(v: &Value) -> Option<i64> {
    let n = v.as_number()?;
    n.as_i64().or_else(|| {
        n.as_f64()
            .filter(|f| f.fract() == 0.0 && f.abs() < 9.2e18)
            .map(
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    reason = "f is a checked integer inside i64 range, so the cast is exact"
                )]
                |f| f as i64,
            )
    })
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// JS `new Date(ms).toISOString()`; None outside JS's Date range (the TS would throw).
pub fn iso_string(ms: i64) -> Option<String> {
    if ms.abs() > 8_640_000_000_000_000 {
        return None;
    }
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(days);
    let year = if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else {
        format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.abs())
    };
    Some(format!(
        "{year}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    ))
}

/// Windows PowerShell 5.1 emits `DateTime` as `/Date(<epoch ms>)/`; PowerShell 7 emits ISO-ish strings.
fn normalize_windows_timestamp(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str().filter(|s| !s.is_empty())?;
    // /\/Date\((-?\d+)\)\//, unanchored: the first occurrence that fits.
    for (at, _) in s.match_indices("/Date(") {
        let body = &s[at + 6..];
        let digits = body.strip_prefix('-').unwrap_or(body);
        let n = digits.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 && digits[n..].starts_with(")/") {
            let lit = &body[..body.len() - digits.len() + n];
            // JS `new Date(f)` truncates toward zero; the saturating cast lands out-of-range
            // values beyond JS's Date range, which iso_string rejects.
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "truncation toward zero is the JS Date TimeClip semantics"
            )]
            let to_ms = |f: f64| f as i64;
            return lit
                .parse::<f64>()
                .ok()
                .filter(|f| f.is_finite())
                .and_then(|f| iso_string(to_ms(f)));
        }
    }
    Some(s.to_string())
}

fn parse_windows_probe(text: &str) -> Option<SquatterInfo> {
    let parsed: Value = serde_json::from_str(text).ok()?;
    let record = match &parsed {
        Value::Array(a) => a.first()?,
        other => other,
    };
    let rec = record.as_object()?;
    let pid = as_i64(rec.get("Id")?)?;
    let non_empty = |k: &str| {
        rec.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Some(SquatterInfo {
        pid: Some(pid),
        name: rec
            .get("ProcessName")
            .and_then(Value::as_str)
            .map(str::to_string),
        started_at: normalize_windows_timestamp(rec.get("StartTime")),
        command: non_empty("CommandLine").or_else(|| non_empty("Path")),
        parent_pid: rec.get("ParentProcessId").and_then(as_i64),
    })
}

/// One `ps -o pid=,ppid=,lstart=,command=` line: pid, ppid, then EXACTLY five lstart tokens, then the
/// command, which may contain spaces. Regex `^\s*(\d+)\s+(\d+)\s+((?:\S+\s+){4}\S+)\s+(\S.*)$`.
#[expect(clippy::similar_names, reason = "pid and ppid are the ps column names")]
fn parse_posix_probe(text: &str) -> Option<SquatterInfo> {
    let line = text.split('\n').next().unwrap_or("");
    let mut rest = line.trim_start_matches(is_js_space);
    let pid = take_digits(&mut rest)?;
    rest = skip_space(rest)?;
    let ppid = take_digits(&mut rest)?;
    rest = skip_space(rest)?;
    let started_from = rest;
    let mut after_token = rest;
    for i in 0..5 {
        let n = after_token.find(is_js_space).unwrap_or(after_token.len());
        if n == 0 {
            return None;
        }
        after_token = &after_token[n..];
        if i < 4 {
            after_token = skip_space(after_token)?;
        }
    }
    let started = &started_from[..started_from.len() - after_token.len()];
    let command = skip_space(after_token)?;
    if command.is_empty() || command.contains(['\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let (pid, ppid) = (pid.parse::<i64>().ok()?, ppid.parse::<i64>().ok()?);
    let command = js_trim(command);
    let first = command.split(is_js_space).next().unwrap_or("");
    let name = first
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(first)
        .to_string();
    Some(SquatterInfo {
        pid: Some(pid),
        name: Some(name),
        started_at: Some(
            started
                .split(is_js_space)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        ),
        command: Some(command.to_string()),
        parent_pid: Some(ppid),
    })
}

fn take_digits<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (d, r) = rest.split_at(n);
    *rest = r;
    (n > 0).then_some(d)
}

/// `\s+`: at least one space, then the rest.
fn skip_space(s: &str) -> Option<&str> {
    let t = s.trim_start_matches(is_js_space);
    (t.len() < s.len()).then_some(t)
}
