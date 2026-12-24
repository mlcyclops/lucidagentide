// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/incident_report.ts`: the self-recovery incident report (pure).

use crate::jsutil::{WS_CLASS, js_trim, utf16_head, utf16_len, utf16_tail};
use regex::{NoExpand, Regex};
use std::sync::OnceLock;

/// GitHub repo that incident issues are filed against.
pub const INCIDENT_REPO: &str = "mlcyclops/lucidagentide";
/// Log tail length kept in the report, in UTF-16 units.
pub const LOG_TAIL_CHARS: usize = 12_000;
/// Max issue body length, in UTF-16 units.
pub const ISSUE_BODY_MAX: usize = 5_500;

/// What went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum IncidentKind {
    /// The last run did not shut down cleanly.
    UncleanShutdown,
    /// Processes from a previous run were still alive.
    LeftoverProcesses,
    /// The previous chat session could not be recovered.
    SessionUnrecoverable,
    /// The engine stopped answering and was restarted.
    EngineUnreachable,
    /// The agent child process failed.
    AgentChildFailed,
    /// Automatic recovery gave up.
    RecoveryExhausted,
}

impl IncidentKind {
    /// The TS string id.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UncleanShutdown => "unclean-shutdown",
            Self::LeftoverProcesses => "leftover-processes",
            Self::SessionUnrecoverable => "session-unrecoverable",
            Self::EngineUnreachable => "engine-unreachable",
            Self::AgentChildFailed => "agent-child-failed",
            Self::RecoveryExhausted => "recovery-exhausted",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::UncleanShutdown => "LUCID did not shut down cleanly last time",
            Self::LeftoverProcesses => "Processes from a previous LUCID run were still running",
            Self::SessionUnrecoverable => "The previous chat session could not be recovered",
            Self::EngineUnreachable => "The LUCID engine stopped answering and was restarted",
            Self::AgentChildFailed => "The agent process for the chat session failed",
            Self::RecoveryExhausted => "LUCID stopped retrying automatic recovery",
        }
    }
}

impl std::str::FromStr for IncidentKind {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        use IncidentKind::*;
        [
            UncleanShutdown,
            LeftoverProcesses,
            SessionUnrecoverable,
            EngineUnreachable,
            AgentChildFailed,
            RecoveryExhausted,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
        .ok_or(())
    }
}

/// How recovery ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum IncidentOutcome {
    /// Recovered automatically.
    Recovered,
    /// Could not recover automatically.
    NotRecovered,
    /// Recovery still running.
    Pending,
}

impl IncidentOutcome {
    /// The TS string id.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recovered => "recovered",
            Self::NotRecovered => "not-recovered",
            Self::Pending => "pending",
        }
    }
    fn text(self) -> &'static str {
        match self {
            Self::Recovered => "Recovered automatically",
            Self::NotRecovered => "Could not recover automatically",
            Self::Pending => "Recovery in progress",
        }
    }
}

impl std::str::FromStr for IncidentOutcome {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        use IncidentOutcome::*;
        [Recovered, NotRecovered, Pending]
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or(())
    }
}

/// Whether `v` names an [`IncidentKind`].
pub fn is_incident_kind(v: &str) -> bool {
    v.parse::<IncidentKind>().is_ok()
}

/// Whether `v` names an [`IncidentOutcome`].
pub fn is_incident_outcome(v: &str) -> bool {
    v.parse::<IncidentOutcome>().is_ok()
}

/// One timeline entry.
#[derive(Debug, Clone, PartialEq)]
pub struct IncidentEvent {
    /// Epoch ms.
    pub at: i64,
    /// What happened.
    pub what: String,
}

/// What recovery did with a leftover process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum IncidentProcessAction {
    /// Stopped.
    Stopped,
    /// Left running.
    LeftRunning,
    /// Stopping failed.
    StopFailed,
}

impl IncidentProcessAction {
    /// The TS string id.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::LeftRunning => "left-running",
            Self::StopFailed => "stop-failed",
        }
    }
}

impl std::str::FromStr for IncidentProcessAction {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        use IncidentProcessAction::*;
        [Stopped, LeftRunning, StopFailed]
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or(())
    }
}

/// A leftover process seen during recovery.
#[derive(Debug, Clone, PartialEq)]
pub struct IncidentProcess {
    /// Process id.
    pub pid: i64,
    /// Process name.
    pub name: String,
    /// Its role in LUCID.
    pub role: String,
    /// Start time, if known.
    pub started_at: Option<String>,
    /// What recovery did with it.
    pub action: IncidentProcessAction,
}

/// A log to include as a redacted tail.
#[derive(Debug, Clone, PartialEq)]
pub struct IncidentLog {
    /// Log name.
    pub name: String,
    /// Full log text.
    pub text: String,
}

/// Input to [`build_incident`].
#[derive(Debug, Clone, PartialEq)]
pub struct IncidentInput {
    /// What went wrong.
    pub kind: IncidentKind,
    /// How recovery ended.
    pub outcome: IncidentOutcome,
    /// Product name.
    pub product: String,
    /// Product version.
    pub version: String,
    /// OS platform.
    pub platform: String,
    /// CPU arch.
    pub arch: String,
    /// One-paragraph summary.
    pub summary: String,
    /// Timeline entries.
    pub events: Vec<IncidentEvent>,
    /// Leftover processes, if any.
    pub processes: Option<Vec<IncidentProcess>>,
    /// Logs to tail, if any.
    pub logs: Option<Vec<IncidentLog>>,
    /// Home folder to redact.
    pub home: Option<String>,
}

/// A built incident report.
#[derive(Debug, Clone, PartialEq)]
pub struct Incident {
    /// Sortable incident id.
    pub id: String,
    /// Epoch ms.
    pub created_at: i64,
    /// What went wrong.
    pub kind: IncidentKind,
    /// How recovery ended.
    pub outcome: IncidentOutcome,
    /// Full redacted report.
    pub markdown: String,
    /// Prefilled issue title.
    pub issue_title: String,
    /// Prefilled issue body.
    pub issue_body: String,
}

const KV_RULE: &str = "KV_RULE";

fn rules() -> &'static Vec<(Regex, &'static str)> {
    static R: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    R.get_or_init(|| {
        let ws = WS_CLASS;
        // (?i-u:..) = ASCII-only case folding, as JS /i without the u flag.
        let src: Vec<(String, &'static str)> = vec![
            (format!("((?i-u:bearer)[{ws}]+)[A-Za-z0-9._~+/=-]{{8,}}"), "${1}<redacted>"),
            (format!("((?i-u:x-api-key)[{ws}]*[:=][{ws}]*)[\"']?[A-Za-z0-9._~+/=-]{{8,}}"), "${1}<redacted>"),
            ("sk-[A-Za-z0-9._-]{8,}".into(), "sk-<redacted>"),
            ("gh[pousr]_[A-Za-z0-9]{12,}".into(), "gh_<redacted>"),
            ("xox[abps]-[A-Za-z0-9-]{10,}".into(), "xox-<redacted>"),
            ("AIza[A-Za-z0-9_-]{20,}".into(), "AIza<redacted>"),
            ("eyJ[A-Za-z0-9_-]{10,}\\.[A-Za-z0-9_-]{10,}\\.[A-Za-z0-9_-]+".into(), "<redacted-jwt>"),
            (
                format!("(\"?(?i-u:api[_-]?key|apikey|access[_-]?token|refresh[_-]?token|id[_-]?token|token|secret|password|passwd|client[_-]?secret|authorization)\"?[{ws}]*[:=][{ws}]*)[\"']?([^\"'{ws},;}}\\]]+)"),
                KV_RULE,
            ),
            ("[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\\.[A-Za-z]{2,}".into(), "<redacted-email>"),
            ("(?-u:\\b)[0-9a-fA-F]{40,}(?-u:\\b)".into(), "<hex>"),
            (
                format!("([A-Za-z]:(?:\\\\\\\\|\\\\|/)(?i-u:Users)(?:\\\\\\\\|\\\\|/))[^\\\\/{ws}\"'`]+"),
                "${1}<user>",
            ),
            (format!("(/(?:home|Users)/)[^/{ws}\"'`]+"), "${1}<user>"),
        ];
        src.into_iter().map(|(p, r)| (Regex::new(&p).expect("redact rule"), r)).collect()
    })
}

fn raw_marker() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(&format!("\"raw\"[{WS_CLASS}]*:")).expect("raw marker regex"))
}

/// Drop every developer diagnostic record from a log. Idempotent.
pub fn strip_diagnostics(text: &str) -> String {
    text.split('\n')
        .filter(|l| !l.contains("[ASKSAGE_DIAG]") && !raw_marker().is_match(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Burn secrets and the home path out of `text`. Idempotent.
///
/// # Panics
/// Never in practice: the escaped home pattern is always a valid regex.
pub fn redact(text: &str, home: Option<&str>) -> String {
    let mut out = text.to_string();
    if let Some(home) = home
        && utf16_len(home) > 3
    {
        // JS Set iteration order is insertion order, duplicates dropped.
        let order = [
            home.to_string(),
            home.replace('\\', "/"),
            home.replace('\\', "\\\\"),
        ];
        let mut done: Vec<&String> = Vec::new();
        for v in &order {
            if done.contains(&v) {
                continue;
            }
            done.push(v);
            let re = Regex::new(&format!("(?i){}", regex::escape(v))).expect("home regex");
            out = re.replace_all(&out, NoExpand("~")).into_owned();
        }
    }
    for (re, rep) in rules() {
        out = if *rep == KV_RULE {
            // JS counts `{8,}` in UTF-16 units; the regex crate counts scalars. Match the run with
            // `+` and apply the 8-unit minimum here. A short run is a failed match at that start,
            // so retry one character later: `password= token="abcdefghijkl"` still hides an inner
            // `token=` match, as in the TS.
            let mut res = String::with_capacity(out.len());
            let mut last = 0;
            let mut pos = 0;
            while let Some(c) = re.captures_at(&out, pos) {
                let m = c.get(0).expect("group 0");
                if utf16_len(&c[2]) >= 8 {
                    res.push_str(&out[last..m.start()]);
                    res.push_str(&c[1]);
                    res.push_str("<redacted>");
                    last = m.end();
                    pos = m.end();
                } else {
                    pos = m.start() + out[m.start()..].chars().next().map_or(1, char::len_utf8);
                }
                if pos > out.len() {
                    break;
                }
            }
            res.push_str(&out[last..]);
            res
        } else {
            re.replace_all(&out, *rep).into_owned()
        };
    }
    out
}

/// Date.prototype.toISOString for a finite ms value, or None when the Date is invalid (|ms| > 8.64e15).
pub fn to_iso_string(ms: f64) -> Option<String> {
    if ms.abs() > 8.64e15 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "abs(ms) <= 8.64e15 was checked, so the truncated value fits i64 exactly (JS TimeClip)"
    )]
    let ms = ms.trunc() as i64;
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // civil from days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    let ys = if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else if y < 0 {
        format!("-{:06}", -y)
    } else {
        format!("+{y:06}")
    };
    Some(format!(
        "{ys}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    ))
}

fn iso(ms: i64) -> String {
    if ms > 0 {
        // ponytail: JS throws RangeError past 8.64e15 ms; here that is "unknown time".
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "mirrors JS: the ms value is a Number (f64)"
        )]
        let msf = ms as f64;
        to_iso_string(msf).unwrap_or_else(|| "unknown time".into())
    } else {
        "unknown time".into()
    }
}

fn to_base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut b = Vec::new();
    while n > 0 {
        // n % 36 < 36, so the index always fits.
        let d = usize::try_from(n % 36).unwrap_or(0);
        b.push(char::from(DIGITS[d]));
        n /= 36;
    }
    b.into_iter().rev().collect()
}

/// A short, sortable id: time plus 4 random base36 chars. `rand` is Math.random.
pub fn incident_id(now: i64, mut rand: impl FnMut() -> f64) -> String {
    let mut stamp: String = iso(now)
        .chars()
        .filter(|c| *c != '-' && *c != ':')
        .collect();
    // .replace(/\.\d+Z$/, "Z")
    if stamp.ends_with('Z')
        && let Some(dot) = stamp.rfind('.')
        && stamp.len() - dot > 2
        && stamp[dot + 1..stamp.len() - 1]
            .bytes()
            .all(|b| b.is_ascii_digit())
    {
        stamp.truncate(dot);
        stamp.push('Z');
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "Math.random() is in [0, 1), so the floor is in [0, 36^4) and fits u64"
    )]
    let n = (rand() * 36f64.powi(4)).floor() as u64;
    format!("{stamp}-{:0>4}", to_base36(n))
}

fn summary_section(
    i: &IncidentInput,
    id: &str,
    now: i64,
    r: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut lines: Vec<String> = vec![
        format!("- Incident: {id}"),
        format!("- Kind: {}", i.kind.as_str()),
        format!("- Outcome: {}", i.outcome.text()),
        format!("- Recorded: {}", iso(now)),
        format!("- Product: {} {}", r(&i.product), r(&i.version)),
        format!("- Platform: {} {}", i.platform, i.arch),
        String::new(),
        r(js_trim(&i.summary)),
        String::new(),
        "### Timeline".into(),
        String::new(),
    ];
    let mut events: Vec<&IncidentEvent> = i.events.iter().collect();
    events.sort_by_key(|e| e.at);
    if events.is_empty() {
        lines.push("- (no events recorded)".into());
    }
    for e in events {
        lines.push(format!("- {}: {}", iso(e.at), r(&e.what)));
    }
    if let Some(ps) = i.processes.as_ref().filter(|p| !p.is_empty()) {
        lines.extend([
            String::new(),
            "### Processes".into(),
            String::new(),
            "| PID | Name | Role | Started | Action |".into(),
            "| --- | --- | --- | --- | --- |".into(),
        ]);
        for p in ps {
            let cell = |s: &str| r(s).replace('|', "/");
            lines.push(format!(
                "| {} | {} | {} | {} | {} |",
                p.pid,
                cell(&p.name),
                cell(&p.role),
                cell(p.started_at.as_deref().unwrap_or("unknown")),
                p.action.as_str()
            ));
        }
    }
    lines
}

/// Build the report. `fixed_id` rebuilds an existing incident under its original id.
pub fn build_incident(
    i: &IncidentInput,
    now: i64,
    mut rand: impl FnMut() -> f64,
    fixed_id: Option<&str>,
) -> Incident {
    let id = match fixed_id {
        Some(f) => f.to_string(),
        None => incident_id(now, &mut rand),
    };
    let home = i.home.as_deref();
    let r = |s: &str| redact(s, home);
    let title = i.kind.title();
    let summary = summary_section(i, &id, now, &r);

    let mut md: Vec<String> = vec![format!("# {title}"), String::new()];
    md.extend(summary.iter().cloned());
    for log in i.logs.iter().flatten() {
        let full = r(&strip_diagnostics(&log.text));
        let n = utf16_len(&full);
        let tail = if n > LOG_TAIL_CHARS {
            format!(
                "[... {} earlier characters omitted ...]\n{}",
                n - LOG_TAIL_CHARS,
                utf16_tail(&full, LOG_TAIL_CHARS)
            )
        } else {
            full
        };
        let body = tail.replace("```", "'''");
        md.extend([
            String::new(),
            format!("### {} (tail, redacted)", r(&log.name)),
            String::new(),
            "```text".into(),
            body,
            "```".into(),
        ]);
    }
    md.extend([
        String::new(),
        "---".into(),
        "Secrets, e-mail addresses, long tokens and your home folder were removed before this file was written.".into(),
        "Prompts, chat transcripts, settings and credential stores are never included. Review it before sharing.".into(),
    ]);

    let mut issue: Vec<String> = vec![format!("**What happened:** {title}."), String::new()];
    issue.extend(summary);
    issue.extend([
        String::new(),
        "_Filed from LUCID's recovery notice. The full redacted report (with log tails) was saved on the reporter's machine and is not included here. Maintainers can ask for it._".into(),
    ]);
    let mut issue_body = issue.join("\n");
    if utf16_len(&issue_body) > ISSUE_BODY_MAX {
        issue_body = format!(
            "{}\n\n_[summary clipped]_",
            utf16_head(&issue_body, ISSUE_BODY_MAX)
        );
    }

    Incident {
        id,
        created_at: now,
        kind: i.kind,
        outcome: i.outcome,
        markdown: format!("{}\n", md.join("\n")),
        issue_title: format!(
            "[incident] {title} ({}, {})",
            i.outcome.text().to_lowercase(),
            r(&i.version)
        ),
        issue_body,
    }
}

/// `application/x-www-form-urlencoded` byte serializer (`URLSearchParams`).
fn form_encode(s: &str, out: &mut String) {
    for b in s.bytes() {
        match b {
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 0xF)]));
            }
        }
    }
}

/// The prefilled new-issue URL.
pub fn issue_url(issue_title: &str, issue_body: &str, repo: Option<&str>) -> String {
    let mut q = String::from("title=");
    form_encode(issue_title, &mut q);
    q.push_str("&body=");
    form_encode(issue_body, &mut q);
    q.push_str("&labels=incident");
    format!(
        "https://github.com/{}/issues/new?{q}",
        repo.unwrap_or(INCIDENT_REPO)
    )
}
