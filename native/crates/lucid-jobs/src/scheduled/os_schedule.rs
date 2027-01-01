// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One OS task per armed scheduled job, and the cloud trigger templates (port of
//! `desktop/os_schedule.ts`, with the escaping helpers and the refusal of
//! `harness/maintainer/os_schedule.ts` that it uses).
//!
//! The plan builders are pure and emit exactly the commands and file text the TypeScript emits, for
//! the platform named in the call. [`apply_wake_task`] is the one place that writes files and runs a
//! command; the home folder and the runner are its caller's.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

use crate::cron::{CronFields, parse_cron};
use crate::js;
use crate::scheduled::store::Job;

/// Task Scheduler's own per-task trigger limit, applied everywhere.
pub const MAX_TRIGGERS: usize = 48;
/// The task fires this many minutes before the job's time.
pub const LEAD_MIN: u32 = 2;
/// The cap of one OS command.
pub const OS_COMMAND_TIMEOUT: Duration = Duration::from_millis(6000);
/// The placeholder in a win32 `register` argv that [`apply_wake_task`] replaces with the task XML file.
pub const TASK_XML: &str = "{task.xml}";

const SYSTEMD_DIR: &str = "~/.config/systemd/user";
const DOW_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const WIN_DOW: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const WIN_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Node's default `maxBuffer` of `spawnSync`.
const OUTPUT_MAX: usize = 1 << 20;

/// The system whose scheduler a plan is for, by Node's `process.platform` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Platform {
    /// Windows (Task Scheduler).
    Win32,
    /// macOS (launchd).
    Darwin,
    /// Linux (systemd user timers).
    Linux,
    /// Anything else: every plan is refused.
    Other(&'static str),
}

impl Platform {
    /// The platform this program runs on.
    #[must_use]
    pub fn current() -> Self {
        match std::env::consts::OS {
            "windows" => Self::Win32,
            "macos" => Self::Darwin,
            "linux" => Self::Linux,
            other => Self::Other(other),
        }
    }

    /// The name as the job list holds it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Win32 => "win32",
            Self::Darwin => "darwin",
            Self::Linux => "linux",
            Self::Other(name) => name,
        }
    }
}

impl Serialize for Platform {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// A cloud provider with a trigger template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloudProvider {
    /// Azure Automation.
    Azure,
    /// AWS Systems Manager.
    Aws,
    /// Google Cloud.
    Gcp,
}

impl CloudProvider {
    /// The provider's name, as `--trigger` takes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Azure => "azure",
            Self::Aws => "aws",
            Self::Gcp => "gcp",
        }
    }
}

/// What is done to a job's task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three things done to a task")]
pub enum WakeTaskAction {
    /// Write the files and register.
    Register,
    /// Stop it firing.
    Disable,
    /// Take it away with its files.
    Remove,
}

impl WakeTaskAction {
    /// The word for it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Disable => "disable",
            Self::Remove => "remove",
        }
    }
}

/// Why a plan is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusalReason {
    /// The schedule does not parse.
    CadenceMalformed,
    /// The schedule is outside its bounds.
    CadenceOutOfRange,
    /// The platform cannot express the schedule exactly.
    CadenceInexpressible,
    /// The job id is not safe in a task name.
    IdInvalid,
    /// There is no launcher path.
    ExeMissing,
    /// An argument cannot be carried exactly.
    ArgUnquotable,
    /// No scheduler mapping for the platform.
    PlatformUnsupported,
    /// The job has no wake nonce.
    NotArmed,
}

impl RefusalReason {
    /// The refusal code.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::CadenceMalformed => "cadence-malformed",
            Self::CadenceOutOfRange => "cadence-out-of-range",
            Self::CadenceInexpressible => "cadence-inexpressible",
            Self::IdInvalid => "id-invalid",
            Self::ExeMissing => "exe-missing",
            Self::ArgUnquotable => "arg-unquotable",
            Self::PlatformUnsupported => "platform-unsupported",
            Self::NotArmed => "not-armed",
        }
    }
}

/// A schedule that cannot be expressed exactly is refused, never approximated.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct ScheduleRefused {
    /// The code.
    pub reason: RefusalReason,
    /// As the user reads it.
    pub message: String,
}

impl fmt::Display for ScheduleRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScheduleRefused {}

fn refused(reason: RefusalReason, message: impl Into<String>) -> ScheduleRefused {
    ScheduleRefused {
        reason,
        message: message.into(),
    }
}

// ── escaping ────────────────────────────────────────────────────────────────────────────────────

/// XML-escapes a plist or task XML value.
#[must_use]
pub fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// POSIX-quotes a token so spaces and shell metacharacters are inert.
#[must_use]
pub fn sh(s: &str) -> String {
    let bare = !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/=:+@,".contains(&b));
    if bare {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Quotes a systemd unit value when it needs it.
#[must_use]
pub fn sd(s: &str) -> String {
    if s.chars()
        .any(|c| js::is_ws(c) || matches!(c, '"' | '\'' | '\\'))
    {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s.to_owned()
    }
}

/// `%` starts a specifier and `$` a variable in `ExecStart`, so both are doubled before quoting.
fn sd_exec(raw: &str) -> String {
    sd(&raw.replace('%', "%%").replace('$', "$$"))
}

/// A string as `JSON.stringify` writes it.
fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

fn has_space(s: &str) -> bool {
    s.chars().any(js::is_ws)
}

/// The argument in double quotes when it holds a space.
fn spaced(s: &str) -> String {
    if has_space(s) {
        format!("\"{s}\"")
    } else {
        s.to_owned()
    }
}

/// The display form of an argv.
fn show(argv: &[String]) -> String {
    argv.iter().map(|a| spaced(a)).collect::<Vec<_>>().join(" ")
}

fn join_numbers(values: &[u32], separator: &str) -> String {
    values
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

fn join_padded(values: &[u32]) -> String {
    values
        .iter()
        .map(|v| format!("{v:02}"))
        .collect::<Vec<_>>()
        .join(",")
}

// ── the wake times ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Slot {
    // Field order is the sort order.
    hour: u32,
    minute: u32,
}

/// `None` is "every one".
struct Days {
    months: Option<Vec<u32>>,
    dom: Option<Vec<u32>>,
    dow: Option<Vec<u32>>,
}

/// The values of a field that already parsed, in the order written. The TypeScript's sets keep that
/// order, and it decides which refusal a schedule with two causes gets.
fn written_order(field: &str, lo: u32, hi: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for part in field.split(',') {
        let mut pieces = part.split('/');
        let range = pieces.next().unwrap_or("");
        let step = pieces.next();
        let number = |s: &str| s.parse::<u32>().unwrap_or(lo);
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (number(a), number(b))
        } else {
            let a = number(range);
            (a, if step.is_some() { hi } else { a })
        };
        let step = step.map_or(1, |s| s.parse::<usize>().unwrap_or(usize::MAX));
        for v in (a..=b).step_by(step.max(1)) {
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

/// The cron's fires shifted [`LEAD_MIN`] earlier, as hour:minute slots plus the day fields.
fn wake_slots(cron: &str, f: &CronFields) -> Result<(Vec<Slot>, Days), ScheduleRefused> {
    let all = |s: &std::collections::BTreeSet<u32>| s.iter().copied().collect::<Vec<_>>();
    let days = Days {
        months: (f.month.len() != 12).then(|| all(&f.month)),
        dom: (!f.dom_any).then(|| all(&f.dom)),
        dow: (!f.dow_any).then(|| all(&f.dow)),
    };
    let text = match js::trim(cron) {
        "@hourly" => "0 * * * *",
        "@daily" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        other => other,
    };
    let mut fields = text.split(js::is_ws).filter(|p| !p.is_empty());
    let minutes = written_order(fields.next().unwrap_or(""), 0, 59);
    let hours = written_order(fields.next().unwrap_or(""), 0, 23);
    let mut slots = Vec::new();
    for &h in &hours {
        for &m in &minutes {
            let (minute, hour) = if m >= LEAD_MIN {
                (m - LEAD_MIN, Some(h))
            } else {
                (m + 60 - LEAD_MIN, h.checked_sub(1))
            };
            let hour = match hour {
                Some(hour) => hour,
                // The wake falls on the previous day: exact only when every day matches.
                None if days.months.is_some() || days.dom.is_some() || days.dow.is_some() => {
                    return Err(refused(
                        RefusalReason::CadenceInexpressible,
                        "the wake would fall on the previous day of a day-restricted schedule; LUCID must stay open for this job",
                    ));
                }
                None => 23,
            };
            slots.push(Slot { hour, minute });
            if slots.len() > MAX_TRIGGERS {
                return Err(refused(
                    RefusalReason::CadenceInexpressible,
                    format!(
                        "the schedule fires more than {MAX_TRIGGERS} times a day; the OS task cannot express it exactly, so LUCID must stay open for this job"
                    ),
                ));
            }
        }
    }
    slots.sort_unstable();
    Ok((slots, days))
}

// ── plans ───────────────────────────────────────────────────────────────────────────────────────

/// win32: the exact argv per action, run without a shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct TaskArgv {
    /// `schtasks /Change /DISABLE`.
    pub disable: Vec<String>,
    /// `schtasks /Delete`.
    pub remove: Vec<String>,
    /// `schtasks /Query`.
    pub query: Vec<String>,
    /// `schtasks /Create`, naming the task XML as [`TASK_XML`]; only in a full plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub register: Option<Vec<String>>,
}

/// What a job's task needs to be disabled, removed or read back: built from the job id alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct WakeTaskControl {
    /// The platform.
    pub platform: Platform,
    /// Shell command (darwin, linux), or the display form of the argv (win32).
    pub disable: String,
    /// As `disable`.
    pub remove: String,
    /// Reads the task back.
    pub query: String,
    /// win32 only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argv: Option<TaskArgv>,
    /// Every file the task owns (`~/`-relative), deleted on remove and on a failed register.
    pub files: Vec<String>,
}

/// The full plan for one armed job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct WakeTaskPlan {
    /// Disable, remove and read back.
    #[serde(flatten)]
    pub control: WakeTaskControl,
    /// The command that registers, or its display form (win32).
    pub register: String,
    /// Where `unit_text` goes (darwin; linux names the timer).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_path: Option<String>,
    /// The plist, the two systemd files behind `# ---- <path> ----` banners, or the task XML.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_text: Option<String>,
    /// What the user should know.
    pub note: String,
}

/// What [`apply_wake_task`] is given: a full plan to register, the id-only one otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[expect(clippy::exhaustive_enums, reason = "the two kinds of plan")]
pub enum TaskPlan {
    /// Disable, remove and read back.
    Control(WakeTaskControl),
    /// Register too.
    Full(WakeTaskPlan),
}

impl TaskPlan {
    /// The part every plan has.
    #[must_use]
    pub fn control(&self) -> &WakeTaskControl {
        match self {
            Self::Control(c) => c,
            Self::Full(p) => &p.control,
        }
    }
}

fn check_job_id(id: &str) -> Result<&str, ScheduleRefused> {
    let safe = (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if safe {
        Ok(id)
    } else {
        Err(refused(
            RefusalReason::IdInvalid,
            format!("job id {} is not safe in a task name", quoted(id)),
        ))
    }
}

/// JS truthiness of a field of the job object.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

fn wake_argv(
    job: &Job,
    exe: &str,
    exe_args: &[String],
    trigger: &str,
) -> Result<Vec<String>, ScheduleRefused> {
    if !truthy(job.0.get("wakeNonce")) {
        return Err(refused(
            RefusalReason::NotArmed,
            "the job has no wake nonce: arm it first",
        ));
    }
    let id = check_job_id(job.id())?;
    if js::trim(exe).is_empty() {
        return Err(refused(RefusalReason::ExeMissing, "no lucid launcher path"));
    }
    let argv: Vec<String> = std::iter::once(exe)
        .chain(exe_args.iter().map(String::as_str))
        .chain(["job", "wake", id, "--trigger", trigger])
        .map(str::to_owned)
        .collect();
    // A newline ends a systemd directive; no control character is legitimate in any argument.
    if let Some(bad) = argv.iter().find(|a| a.bytes().any(|b| b < 0x20)) {
        return Err(refused(
            RefusalReason::ArgUnquotable,
            format!(
                "the wake command argument {} contains a control character",
                quoted(bad)
            ),
        ));
    }
    Ok(argv)
}

fn launchd_label(id: &str) -> String {
    format!("com.techlead187.lucid.job.{id}")
}

fn systemd_unit(id: &str) -> String {
    format!("lucid-job-{id}")
}

/// The Windows task name. The installer's uninstaller deletes every `LUCID Job *` task.
#[must_use]
pub fn win_task_name(id: &str) -> String {
    format!("LUCID Job {id}")
}

fn system32(root: Option<&str>, program: &str) -> String {
    let root = root.filter(|r| !r.is_empty()).unwrap_or("C:\\Windows");
    format!("{root}\\System32\\{program}")
}

/// `schtasks.exe` by absolute path, so `PATH` cannot substitute it.
#[must_use]
pub fn schtasks_exe(system_root: Option<&str>) -> String {
    system32(system_root, "schtasks.exe")
}

/// `conhost.exe` by absolute path.
#[must_use]
pub fn conhost_exe(system_root: Option<&str>) -> String {
    system32(system_root, "conhost.exe")
}

/// Disable, remove and read back the task of job `job_id`. Needs no schedule and no launcher, so a
/// job that can no longer be planned (or is being deleted) still loses its task.
///
/// # Errors
/// An unsafe id, or a platform with no scheduler mapping.
pub fn wake_task_removal_plan(
    platform: Platform,
    job_id: &str,
    system_root: Option<&str>,
) -> Result<WakeTaskControl, ScheduleRefused> {
    let id = check_job_id(job_id)?;
    match platform {
        Platform::Darwin => {
            let label = launchd_label(id);
            let path = format!("\"$HOME/Library/LaunchAgents/{label}.plist\"");
            Ok(WakeTaskControl {
                platform,
                disable: format!(
                    "launchctl bootout gui/$(id -u)/{label}; launchctl disable gui/$(id -u)/{label}"
                ),
                remove: format!("launchctl bootout gui/$(id -u)/{label}; rm -f {path}"),
                query: format!("launchctl print gui/$(id -u)/{label}"),
                argv: None,
                files: vec![format!("~/Library/LaunchAgents/{label}.plist")],
            })
        }
        Platform::Linux => {
            let unit = systemd_unit(id);
            Ok(WakeTaskControl {
                platform,
                disable: format!("systemctl --user disable --now {unit}.timer"),
                remove: format!(
                    "systemctl --user disable --now {unit}.timer; rm -f {SYSTEMD_DIR}/{unit}.service {SYSTEMD_DIR}/{unit}.timer; systemctl --user daemon-reload"
                ),
                query: format!("systemctl --user list-timers {unit}.timer"),
                argv: None,
                files: vec![
                    format!("{SYSTEMD_DIR}/{unit}.service"),
                    format!("{SYSTEMD_DIR}/{unit}.timer"),
                ],
            })
        }
        Platform::Win32 => {
            let exe = schtasks_exe(system_root);
            let tn = win_task_name(id);
            let argv = |parts: &[&str]| {
                std::iter::once(exe.as_str())
                    .chain(parts.iter().copied())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            let argv = TaskArgv {
                disable: argv(&["/Change", "/TN", &tn, "/DISABLE"]),
                remove: argv(&["/Delete", "/TN", &tn, "/F"]),
                query: argv(&["/Query", "/TN", &tn, "/V", "/FO", "LIST"]),
                register: None,
            };
            Ok(WakeTaskControl {
                platform,
                disable: show(&argv.disable),
                remove: show(&argv.remove),
                query: show(&argv.query),
                argv: Some(argv),
                files: Vec::new(),
            })
        }
        Platform::Other(name) => Err(unsupported(name)),
    }
}

fn unsupported(name: &str) -> ScheduleRefused {
    refused(
        RefusalReason::PlatformUnsupported,
        format!("no OS scheduler mapping for {name}"),
    )
}

fn darwin_plan(job: &Job, argv: &[String]) -> Result<WakeTaskPlan, ScheduleRefused> {
    let (slots, days) = slots_of(job)?;
    let label = launchd_label(job.id());
    let mut day_dicts: Vec<Vec<(&str, u32)>> = Vec::new();
    let months: Vec<Option<u32>> = days
        .months
        .as_ref()
        .map_or_else(|| vec![None], |m| m.iter().copied().map(Some).collect());
    for month in months {
        let base: Vec<(&str, u32)> = month.map(|m| ("Month", m)).into_iter().collect();
        if days.dom.is_none() && days.dow.is_none() {
            day_dicts.push(base.clone());
        }
        let keyed = days
            .dom
            .iter()
            .flatten()
            .map(|&d| ("Day", d))
            .chain(days.dow.iter().flatten().map(|&w| ("Weekday", w)));
        for entry in keyed {
            let mut dict = base.clone();
            dict.push(entry);
            day_dicts.push(dict);
        }
    }
    let mut entries = Vec::new();
    for slot in &slots {
        for dict in &day_dicts {
            let keys = dict
                .iter()
                .copied()
                .chain([("Hour", slot.hour), ("Minute", slot.minute)])
                .map(|(k, v)| format!("      <key>{k}</key>\n      <integer>{v}</integer>"))
                .collect::<Vec<_>>()
                .join("\n");
            entries.push(format!("    <dict>\n{keys}\n    </dict>"));
        }
    }
    let arguments = argv
        .iter()
        .map(|a| format!("    <string>{}</string>", xml(a)))
        .collect::<Vec<_>>()
        .join("\n");
    let entries = entries.join("\n");
    // AbandonProcessGroup: a headless engine the wake started outlives `lucid job wake` when a window
    // attached to it; without it launchd kills the job's whole process group when the CLI exits.
    let unit_text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \x20 <key>Label</key>\n  <string>{label}</string>\n\
         \x20 <key>ProgramArguments</key>\n  <array>\n{arguments}\n  </array>\n\
         \x20 <key>StartCalendarInterval</key>\n  <array>\n{entries}\n  </array>\n\
         \x20 <key>RunAtLoad</key>\n  <false/>\n\
         \x20 <key>AbandonProcessGroup</key>\n  <true/>\n\
         \x20 <key>ProcessType</key>\n  <string>Background</string>\n\
         </dict>\n</plist>\n"
    );
    let path = format!("\"$HOME/Library/LaunchAgents/{label}.plist\"");
    let boot = format!("launchctl bootstrap gui/$(id -u) {path}");
    Ok(WakeTaskPlan {
        control: wake_task_removal_plan(Platform::Darwin, job.id(), None)?,
        // bootout is asynchronous: a bootstrap straight after it can fail on a re-register, so retry once.
        register: format!(
            "launchctl bootout gui/$(id -u)/{label} 2>/dev/null; launchctl enable gui/$(id -u)/{label}; {boot} || {{ sleep 1; {boot}; }}"
        ),
        unit_path: Some(format!("~/Library/LaunchAgents/{label}.plist")),
        unit_text: Some(unit_text),
        note: "A per-user LaunchAgent (no root). launchd runs a calendar job missed while the Mac slept when it wakes; it does not wake the Mac by itself (use `pmset repeat` for that). A logged-off user has no gui domain, so nothing runs.".to_owned(),
    })
}

fn slots_of(job: &Job) -> Result<(Vec<Slot>, Days), ScheduleRefused> {
    let cron = job.text("cron");
    let fields = parse_cron(cron).ok_or_else(|| malformed(cron))?;
    wake_slots(cron, &fields)
}

fn malformed(cron: &str) -> ScheduleRefused {
    refused(
        RefusalReason::CadenceMalformed,
        format!("\"{cron}\" is not a schedule"),
    )
}

fn linux_plan(job: &Job, argv: &[String]) -> Result<WakeTaskPlan, ScheduleRefused> {
    // systemd takes the program path as it reads (`$$` stays two) and rejects a quote or backslash in it.
    let program = argv.first().map_or("", String::as_str);
    if program.contains(['$', '"', '\'', '\\']) {
        return Err(refused(
            RefusalReason::ArgUnquotable,
            format!(
                "systemd cannot run a program whose path holds $, a quote or a backslash: {}",
                quoted(program)
            ),
        ));
    }
    let (slots, days) = slots_of(job)?;
    let id = job.id();
    let unit = systemd_unit(id);
    let dir = SYSTEMD_DIR;
    let mo = days
        .months
        .as_deref()
        .map_or_else(|| "*".to_owned(), join_padded);
    // crontab turns % into a newline and escaping it is ambiguous, so a command holding % or a
    // backslash gets no cron line at all, never a guessed escape.
    let cron_safe = !argv.iter().any(|a| a.contains(['%', '\\']));
    let cmd = argv.iter().map(|a| sh(a)).collect::<Vec<_>>().join(" ");
    let mut lines = Vec::new();
    let mut cron_lines = Vec::new();
    let or_star = |v: &Option<Vec<u32>>| {
        v.as_deref()
            .map_or_else(|| "*".to_owned(), |v| join_numbers(v, ","))
    };
    for slot in &slots {
        let hm = format!("{:02}:{:02}:00", slot.hour, slot.minute);
        if days.dom.is_none() && days.dow.is_none() {
            lines.push(format!("OnCalendar=*-{mo}-* {hm}"));
        }
        if let Some(dom) = &days.dom {
            lines.push(format!("OnCalendar=*-{mo}-{} {hm}", join_padded(dom)));
        }
        if let Some(dow) = &days.dow {
            let names = dow
                .iter()
                .filter_map(|&d| usize::try_from(d).ok().and_then(|d| DOW_NAMES.get(d)))
                .copied()
                .collect::<Vec<_>>()
                .join(",");
            lines.push(format!("OnCalendar={names} *-{mo}-* {hm}"));
        }
        // crontab keeps the day-of-month OR weekday rule itself, so one line per slot is exact.
        cron_lines.push(format!(
            "{} {} {} {} {} {cmd}",
            slot.minute,
            slot.hour,
            or_star(&days.dom),
            or_star(&days.months),
            or_star(&days.dow)
        ));
    }
    let exec = argv
        .iter()
        .map(|a| sd_exec(a))
        .collect::<Vec<_>>()
        .join(" ");
    let lines = lines.join("\n");
    // No WakeSystem=: it needs privileges a user timer does not have. KillMode=process: the oneshot
    // service's cgroup is not killed when `lucid job wake` exits, so an engine a window attached to
    // keeps running.
    let unit_text = format!(
        "# ---- {dir}/{unit}.service ----\n[Unit]\nDescription=LUCID scheduled job wake ({id})\n\n[Service]\nType=oneshot\nKillMode=process\nExecStart={exec}\n\n\
         # ---- {dir}/{unit}.timer ----\n[Unit]\nDescription=LUCID scheduled job wake timer ({id})\n\n[Timer]\n{lines}\nPersistent=true\nUnit={unit}.service\n\n[Install]\nWantedBy=timers.target\n"
    );
    let crontab = if cron_safe {
        cron_lines.join("\n")
    } else {
        "(none: the command path holds % or a backslash, which crontab cannot carry unambiguously)"
            .to_owned()
    };
    Ok(WakeTaskPlan {
        control: wake_task_removal_plan(Platform::Linux, id, None)?,
        register: format!(
            "systemctl --user daemon-reload && systemctl --user enable --now {unit}.timer"
        ),
        unit_path: Some(format!("{dir}/{unit}.timer")),
        unit_text: Some(unit_text),
        note: format!(
            "Write both files (split on the \"# ---- <path> ----\" banners), then register. A user timer runs only while the user's systemd instance runs (loginctl enable-linger for logged-off runs); it does not wake a sleeping machine. LUCID does not apply a crontab; for a host without systemd --user, these lines are the exact equivalent:\n{crontab}"
        ),
    })
}

/// The local time `slot` on `day`, a time that does not exist or exists twice read as JavaScript
/// reads it.
fn at_time(tz: &TimeZone, day: Date, hour: i8, minute: i8) -> Option<Zoned> {
    tz.to_zoned(day.at(hour, minute, 0, 0)).ok()
}

fn boundary(now: i64, slot: Slot) -> Option<Zoned> {
    let tz = TimeZone::system();
    let today = Timestamp::from_millisecond(now)
        .ok()?
        .to_zoned(tz.clone())
        .date();
    let hour = i8::try_from(slot.hour).ok()?;
    let minute = i8::try_from(slot.minute).ok()?;
    let at = at_time(&tz, today, hour, minute)?;
    if at.timestamp().as_millisecond() >= now {
        return Some(at);
    }
    // A day on from the time as resolved, which a clock change may have moved.
    at_time(&tz, at.date().tomorrow().ok()?, at.hour(), at.minute())
}

/// The first local time at or after `now` with this hour and minute. A boundary in the past would
/// count as a missed start and fire once right after registration.
fn start_boundary(now: i64, slot: Slot) -> String {
    boundary(now, slot).map_or_else(
        || "NaN-NaN-NaNTNaN:NaN:00".to_owned(),
        |at| {
            format!(
                "{}-{:02}-{:02}T{:02}:{:02}:00",
                at.year(),
                at.month(),
                at.day(),
                at.hour(),
                at.minute()
            )
        },
    )
}

/// `<Name/>` for each value, `base` being the value of the first name.
fn tags(names: &[&str], values: &[u32], base: usize) -> String {
    values
        .iter()
        .filter_map(|&v| usize::try_from(v).ok())
        .filter_map(|v| names.get(v.checked_sub(base)?))
        .map(|n| format!("<{n}/>"))
        .collect::<Vec<_>>()
        .concat()
}

/// Cron's day-of-month OR weekday rule: one Task Scheduler rule for each, so either one fires.
fn win_rules(days: &Days) -> Vec<String> {
    let mut rules = Vec::new();
    if let Some(dow) = &days.dow {
        rules.push(format!(
            "<ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>{}</DaysOfWeek></ScheduleByWeek>",
            tags(&WIN_DOW, dow, 0)
        ));
    }
    if days.dom.is_some() || days.months.is_some() {
        let every_day: Vec<u32> = (1..=31).collect();
        let every_month: Vec<u32> = (1..=12).collect();
        let dom = days
            .dom
            .as_deref()
            .unwrap_or(&every_day)
            .iter()
            .map(|d| format!("<Day>{d}</Day>"))
            .collect::<Vec<_>>()
            .concat();
        let months = tags(
            &WIN_MONTHS,
            days.months.as_deref().unwrap_or(&every_month),
            1,
        );
        rules.push(format!(
            "<ScheduleByMonth><DaysOfMonth>{dom}</DaysOfMonth><Months>{months}</Months></ScheduleByMonth>"
        ));
    }
    if rules.is_empty() {
        rules.push("<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>".to_owned());
    }
    rules
}

fn win_plan(
    job: &Job,
    argv: &[String],
    now: i64,
    system_root: Option<&str>,
) -> Result<WakeTaskPlan, ScheduleRefused> {
    let (slots, days) = slots_of(job)?;
    // Task Scheduler expands %VAR% in Command and Arguments, and CreateProcess cannot quote a `"` or
    // an argument ending in a backslash; refuse those instead of encoding them.
    if let Some(a) = argv
        .iter()
        .find(|a| a.contains(['"', '%']) || a.ends_with('\\'))
    {
        return Err(refused(
            RefusalReason::ArgUnquotable,
            format!(
                "Task Scheduler cannot carry this argument exactly: {}; LUCID must stay open for this job",
                quoted(a)
            ),
        ));
    }
    if days.dow.is_some() && days.months.is_some() {
        return Err(refused(
            RefusalReason::CadenceInexpressible,
            "Task Scheduler cannot express weekdays limited to some months; LUCID must stay open for this job",
        ));
    }
    let rules = win_rules(&days);
    if slots.len() * rules.len() > MAX_TRIGGERS {
        return Err(refused(
            RefusalReason::CadenceInexpressible,
            format!(
                "the schedule needs more than {MAX_TRIGGERS} Task Scheduler triggers; LUCID must stay open for this job"
            ),
        ));
    }
    let mut triggers = Vec::new();
    for &slot in &slots {
        let start = start_boundary(now, slot);
        for rule in &rules {
            triggers.push(format!(
                "    <CalendarTrigger><StartBoundary>{start}</StartBoundary><Enabled>true</Enabled>{rule}</CalendarTrigger>"
            ));
        }
    }
    // `lucid.exe` is a console program: conhost.exe --headless (Windows 10 1809+) hosts it with no
    // window. Its argument line is `--headless <exe> <args>`, with the exe always quoted.
    let mut line = String::from("--headless");
    for (i, a) in argv.iter().enumerate() {
        line.push(' ');
        if i == 0 {
            line.push('"');
            line.push_str(a);
            line.push('"');
        } else {
            line.push_str(&spaced(a));
        }
    }
    let id = job.id();
    let triggers = triggers.join("\n");
    let command = xml(&conhost_exe(system_root));
    let line = xml(&line);
    // InteractiveToken: runs only while the user is logged on (a locked screen is fine). No stored password.
    let unit_text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n\
         \x20 <RegistrationInfo><Description>LUCID scheduled job wake ({id})</Description></RegistrationInfo>\n\
         \x20 <Triggers>\n{triggers}\n  </Triggers>\n\
         \x20 <Principals><Principal id=\"Author\"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\n\
         \x20 <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><Enabled>true</Enabled><WakeToRun>true</WakeToRun></Settings>\n\
         \x20 <Actions Context=\"Author\"><Exec><Command>{command}</Command><Arguments>{line}</Arguments></Exec></Actions>\n\
         </Task>\n"
    );
    let mut control = wake_task_removal_plan(Platform::Win32, id, system_root)?;
    let register: Vec<String> = [
        schtasks_exe(system_root).as_str(),
        "/Create",
        "/F",
        "/TN",
        &win_task_name(id),
        "/XML",
        TASK_XML,
    ]
    .map(str::to_owned)
    .into();
    let shown = show(&register);
    if let Some(argv) = &mut control.argv {
        argv.register = Some(register);
    }
    Ok(WakeTaskPlan {
        control,
        register: shown,
        unit_path: None,
        unit_text: Some(unit_text),
        note: "Runs only when the user is logged on (a locked screen is fine), with no console window; WakeToRun wakes the machine from sleep.".to_owned(),
    })
}

/// What [`wake_task_plan`] plans from.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct PlanRequest<'a> {
    /// The system to plan for.
    pub platform: Platform,
    /// The armed job.
    pub job: &'a Job,
    /// The `lucid` launcher.
    pub exe: &'a str,
    /// Arguments before `job wake`.
    pub exe_args: &'a [String],
    /// The registration time in milliseconds (the Windows `StartBoundary`, in the system time zone).
    pub now: i64,
    /// `%SystemRoot%`, which locates System32 on Windows; `C:\Windows` without one.
    pub system_root: Option<&'a str>,
}

/// The OS task for one armed job.
///
/// # Errors
/// The job cannot be expressed exactly on the platform.
pub fn wake_task_plan(o: &PlanRequest<'_>) -> Result<WakeTaskPlan, ScheduleRefused> {
    let argv = wake_argv(o.job, o.exe, o.exe_args, "os")?;
    let cron = o.job.text("cron");
    if parse_cron(cron).is_none() {
        return Err(malformed(cron));
    }
    match o.platform {
        Platform::Darwin => darwin_plan(o.job, &argv),
        Platform::Linux => linux_plan(o.job, &argv),
        Platform::Win32 => win_plan(o.job, &argv, o.now, o.system_root),
        Platform::Other(name) => Err(unsupported(name)),
    }
}

// ── cloud templates: run on the machine through the provider's own agent ────────────────────────

/// The template for one provider; every one runs the same `lucid job wake` command. No secret is in
/// it: the command reads the job's wake nonce from the user's own job store on that machine.
///
/// # Errors
/// An unsafe id (it lands in a shell or `PowerShell` line).
pub fn cloud_wake_template(
    provider: CloudProvider,
    job_id: &str,
    exe: Option<&str>,
) -> Result<String, ScheduleRefused> {
    let exe = exe.unwrap_or("lucid");
    let id = check_job_id(job_id)?;
    let cmd = format!("job wake {id} --trigger {}", provider.as_str());
    Ok(match provider {
        CloudProvider::Azure => format!(
            "# Azure Automation runbook (PowerShell) for a Hybrid Runbook Worker on the machine running LUCID.\n\
             # Run it as the LUCID user (worker run-as). Link it to an Automation schedule two minutes before the job's time.\n\
             & \"{exe}\" {cmd}\nif ($LASTEXITCODE -ne 0) {{ throw \"lucid job wake exited $LASTEXITCODE\" }}\n"
        ),
        CloudProvider::Aws => {
            let document = json!({
                "schemaVersion": "2.2",
                "description": format!("LUCID: wake scheduled job {id}. Associate with a State Manager cron two minutes before the job's time."),
                "mainSteps": [{ "action": "aws:runShellScript", "name": "lucidJobWake", "inputs": { "runCommand": [format!("sudo -H -u \"$LUCID_USER\" {exe} {cmd}")] } }],
            });
            format!("{document:#}\n")
        }
        CloudProvider::Gcp => format!(
            "#!/bin/sh\n# Google Cloud: deliver with an OS Config guest policy or a Pub/Sub pull subscriber on the VM, triggered by\n\
             # a Cloud Scheduler job two minutes before the job's time. Runs as the LUCID user.\n\
             exec sudo -H -u \"$LUCID_USER\" {exe} {cmd}\n"
        ),
    })
}

// ── applying a plan (the one side-effecting part) ───────────────────────────────────────────────

/// What one command left, as `spawnSync` reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct RunOutput {
    /// The exit code; `None` when it did not exit.
    pub status: Option<i32>,
    /// Its output.
    pub stdout: String,
    /// Its messages.
    pub stderr: String,
    /// Why it could not be run or waited for.
    pub error: Option<String>,
}

/// Runs one command without a shell. `argv` holds the program and its arguments.
pub trait CommandRunner {
    /// Runs it.
    fn run(&self, argv: &[String]) -> RunOutput;
}

/// The real runner: capped at [`OS_COMMAND_TIMEOUT`].
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "no fields")]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, argv: &[String]) -> RunOutput {
        let Some((program, rest)) = argv.split_first() else {
            return RunOutput::default();
        };
        let mut command = Command::new(program);
        command.args(rest);
        match lucid_base::child::run_held(command, OS_COMMAND_TIMEOUT, OUTPUT_MAX) {
            Ok(done) => RunOutput {
                status: done.code,
                stdout: String::from_utf8_lossy(&done.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&done.stderr).into_owned(),
                error: None,
            },
            Err(e) => {
                let code = match e.kind() {
                    io::ErrorKind::NotFound => Some("ENOENT"),
                    io::ErrorKind::TimedOut => Some("ETIMEDOUT"),
                    io::ErrorKind::PermissionDenied => Some("EACCES"),
                    io::ErrorKind::FileTooLarge => Some("ENOBUFS"),
                    _ => None,
                };
                RunOutput {
                    error: Some(code.map_or_else(
                        || e.to_string(),
                        |code| format!("spawnSync {program} {code}"),
                    )),
                    ..RunOutput::default()
                }
            }
        }
    }
}

/// Where and how [`apply_wake_task`] acts.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct ApplyDeps<'a> {
    /// The home folder that `~/` files are under.
    pub home: &'a Path,
    /// Runs the commands ([`SystemRunner`] in the engine).
    pub runner: &'a dyn CommandRunner,
    /// The value of `LUCID_JOB_OS_TASKS` ([`os_tasks_setting`] in the engine); `0` turns all of it off.
    pub os_tasks: Option<&'a str>,
}

impl fmt::Debug for ApplyDeps<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApplyDeps")
            .field("home", &self.home)
            .field("os_tasks", &self.os_tasks)
            .finish_non_exhaustive()
    }
}

/// This process's `LUCID_JOB_OS_TASKS`.
#[must_use]
pub fn os_tasks_setting() -> Option<String> {
    std::env::var("LUCID_JOB_OS_TASKS").ok()
}

/// Whether the OS took it, and what it said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct ApplyResult {
    /// The command succeeded.
    pub ok: bool,
    /// At most 400 characters of it.
    pub output: String,
}

fn failed(output: impl Into<String>) -> ApplyResult {
    ApplyResult {
        ok: false,
        output: output.into(),
    }
}

fn run_argv(deps: &ApplyDeps<'_>, argv: &[String]) -> ApplyResult {
    let r = deps.runner.run(argv);
    let both = format!("{}{}", r.stdout, r.stderr);
    let mut output = js::trim(&both);
    if output.is_empty() {
        output = r.error.as_deref().unwrap_or("");
    }
    ApplyResult {
        ok: r.status == Some(0),
        output: js::head(output, 400).to_owned(),
    }
}

/// win32 runs the plan's argv; elsewhere the plan's shell command.
fn command(plan: &TaskPlan, action: WakeTaskAction) -> Vec<String> {
    let control = plan.control();
    let argv = control.argv.as_ref().and_then(|v| match action {
        WakeTaskAction::Register => v.register.as_ref(),
        WakeTaskAction::Disable => Some(&v.disable),
        WakeTaskAction::Remove => Some(&v.remove),
    });
    if let Some(argv) = argv {
        return argv.clone();
    }
    let shell = match (action, plan) {
        (WakeTaskAction::Register, TaskPlan::Full(p)) => p.register.as_str(),
        (WakeTaskAction::Register, TaskPlan::Control(_)) => "",
        (WakeTaskAction::Disable, _) => control.disable.as_str(),
        (WakeTaskAction::Remove, _) => control.remove.as_str(),
    };
    ["/bin/sh", "-c", shell].map(str::to_owned).into()
}

fn expand_home(home: &Path, path: &str) -> PathBuf {
    path.strip_prefix("~/")
        .map_or_else(|| PathBuf::from(path), |rest| home.join(rest))
}

/// `rmSync(path, { force: true })`.
fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A new file only the user can read.
fn create_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    // The umask may have taken bits away.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    file.write_all(data)
}

/// Temporary file then rename: a link at `path` is replaced, never written through.
fn write_unit(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".tmp-{}", std::process::id()));
    let temp = PathBuf::from(temp);
    remove_if_there(&temp)?;
    create_private(&temp, text.as_bytes())?;
    fs::rename(&temp, path)
}

/// The files of a linux plan: what follows each `# ---- <path> ----` line.
fn unit_files(text: &str) -> Vec<(&str, &str)> {
    let mut banners = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        let name = line
            .strip_prefix("# ---- ")
            .and_then(|l| l.strip_suffix(" ----\n"))
            .filter(|n| !n.is_empty());
        if let Some(name) = name {
            banners.push((name, at, end));
        }
        at = end;
    }
    let ends = banners.iter().skip(1).map(|b| b.1).chain([text.len()]);
    banners
        .iter()
        .zip(ends)
        .map(|(&(name, _, from), to)| (name, &text[from..to]))
        .collect()
}

/// A folder of this call alone, as `mkdtemp` makes.
fn private_temp_dir() -> io::Result<PathBuf> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let dir = std::env::temp_dir().join(format!("lucid-task-{:016x}", u64::from_le_bytes(bytes)));
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets a mode"))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    Ok(dir)
}

/// The task XML as Task Scheduler exports it: UTF-16LE with a byte order mark.
#[must_use]
pub fn task_xml_bytes(text: &str) -> Vec<u8> {
    std::iter::once(0xfeff)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn register(
    plan: &TaskPlan,
    full: &WakeTaskPlan,
    deps: &ApplyDeps<'_>,
    written: &mut Vec<PathBuf>,
) -> io::Result<ApplyResult> {
    let text = full.unit_text.as_deref().filter(|t| !t.is_empty());
    if let (Some(path), Some(text)) = (full.unit_path.as_deref(), text) {
        let files = if full.control.platform == Platform::Linux {
            unit_files(text)
        } else {
            vec![(path, text)]
        };
        for (path, text) in files {
            let path = expand_home(deps.home, path);
            write_unit(&path, text)?;
            written.push(path);
        }
    }
    let mut argv = command(plan, WakeTaskAction::Register);
    let Some(text) = text.filter(|_| full.control.argv.is_some()) else {
        return Ok(run_argv(deps, &argv));
    };
    // win32: schtasks straight from argv. The task XML goes through a private temporary file.
    let dir = private_temp_dir()?;
    let file = dir.join("task.xml");
    let result = create_private(&file, &task_xml_bytes(text)).map(|()| {
        let file = file.to_string_lossy();
        for a in &mut argv {
            if a == TASK_XML {
                *a = file.clone().into_owned();
            }
        }
        run_argv(deps, &argv)
    });
    // What cannot be removed here stays in the temporary folder, which the system clears.
    let _ = fs::remove_dir_all(&dir);
    result
}

/// Writes the files and runs the command for `action`: a full plan for `register`, the id-only one
/// for `disable` and `remove`. The result says what happened. A failed register is rolled back (the
/// task removed, every file it wrote deleted), so nothing can activate at the next login while the
/// job says unregistered.
pub fn apply_wake_task(
    plan: &TaskPlan,
    action: WakeTaskAction,
    deps: &ApplyDeps<'_>,
) -> ApplyResult {
    if deps.os_tasks == Some("0") {
        return failed("OS tasks are off (LUCID_JOB_OS_TASKS=0)");
    }
    if action != WakeTaskAction::Register {
        let result = run_argv(deps, &command(plan, action));
        if action == WakeTaskAction::Remove {
            for f in &plan.control().files {
                if let Err(e) = remove_if_there(&expand_home(deps.home, f)) {
                    return failed(e.to_string());
                }
            }
        }
        return result;
    }
    let TaskPlan::Full(full) = plan else {
        return failed("no registration plan");
    };
    let mut written = Vec::new();
    let result = register(plan, full, deps, &mut written).unwrap_or_else(|e| failed(e.to_string()));
    if !result.ok {
        // Roll back: a half-registered task must not activate later.
        run_argv(deps, &command(plan, WakeTaskAction::Remove));
        for f in written {
            // Best effort; the result already says the register failed.
            let _ = remove_if_there(&f);
        }
    }
    result
}
