// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/incident_store.ts`: where incident reports live on disk.

use crate::incident_report::{
    IncidentEvent, IncidentInput, IncidentKind, IncidentLog, IncidentOutcome, IncidentProcess,
    IncidentProcessAction, LOG_TAIL_CHARS, build_incident, incident_id, redact, strip_diagnostics,
};
use crate::json::Value;
use crate::jsutil::{Json, math_random, utf16_head, utf16_len, utf16_tail};
use regex::Regex;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// How many incident records are kept on disk.
pub const INCIDENT_KEEP: usize = 20;
const TEXT_MAX: usize = 2_000;
const NAME_MAX: usize = 300;
const EVENTS_MAX: usize = 200;
const PROCESSES_MAX: usize = 200;
const LOGS_MAX: usize = 4;

/// An incident's input as stored: every text redacted, logs without diagnostics, bounded; `home` is None.
pub type StoredInput = IncidentInput;

#[derive(Debug, Clone, PartialEq)]
/// A stored incident as listed to the UI.
pub struct IncidentMeta {
    /// Incident id.
    pub id: String,
    /// Creation time (ms since epoch).
    pub created_at: i64,
    /// Incident kind.
    pub kind: IncidentKind,
    /// How the incident ended.
    pub outcome: IncidentOutcome,
    /// Prefilled issue title.
    pub issue_title: String,
    /// Prefilled issue body.
    pub issue_body: String,
    /// Path of the stored record.
    pub report_path: PathBuf,
    /// Whether the user has seen it.
    pub seen: bool,
    /// The stored (redacted) input.
    pub input: StoredInput,
}

#[derive(Debug, Clone, PartialEq)]
/// Changes applied by [`update_incident`].
pub struct IncidentPatch {
    /// New outcome.
    pub outcome: IncidentOutcome,
    /// Events to append.
    pub events: Option<Vec<IncidentEvent>>,
    /// Replacement summary.
    pub summary: Option<String>,
}

#[derive(Debug, Clone)]
struct StoredRecord {
    id: String,
    created_at: i64,
    seen: bool,
    input: StoredInput,
}

/// A home folder argument: a path text, or None for the OS home.
pub trait HomeArg {
    /// The home path text, or None for the OS home.
    fn home(&self) -> Option<&str>;
}
impl HomeArg for &str {
    fn home(&self) -> Option<&str> {
        Some(self)
    }
}
impl HomeArg for &String {
    fn home(&self) -> Option<&str> {
        Some(self)
    }
}
impl HomeArg for Option<&str> {
    fn home(&self) -> Option<&str> {
        *self
    }
}
impl HomeArg for Option<&String> {
    fn home(&self) -> Option<&str> {
        self.map(String::as_str)
    }
}

fn os_home() -> String {
    crate::jsutil::os_home_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Lexical path.resolve.
fn resolve(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    None | Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The engine data root, resolved, or None: unset (None reads `LUCID_DATA_ROOT`), relative, inside `~/.omp`, or with no
/// home folder to tell.
#[expect(
    clippy::needless_pass_by_value,
    reason = "public API takes `home` by value like the TS optional arg"
)]
pub fn engine_data_root(data_root: Option<&str>, home: impl HomeArg) -> Option<PathBuf> {
    let env;
    let dr = if let Some(d) = data_root {
        d
    } else {
        env = std::env::var("LUCID_DATA_ROOT").unwrap_or_default();
        &env
    };
    if dr.is_empty() || !Path::new(dr).is_absolute() {
        return None;
    }
    let home = home
        .home()
        .map_or_else(crate::jsutil::os_home_dir, |h| Some(PathBuf::from(h)));
    data_root_under(dr, home.as_deref())
}

/// The absolute data root `dr`, resolved, unless it is inside `<home>/.omp`. No home folder: no data root.
fn data_root_under(dr: &str, home: Option<&Path>) -> Option<PathBuf> {
    let root = resolve(Path::new(dr));
    let omp = resolve(&home?.join(".omp"));
    let inside = if cfg!(windows) {
        inside_ignoring_case(&root, &omp)
    } else {
        root.starts_with(&omp)
    };
    if inside {
        return None;
    }
    Some(root)
}

/// `root` is `base` or below it, comparing components without case, as `path.win32.relative`
/// does, so `C:\Users\Bob\.OMP` is still inside `C:\Users\bob\.omp`.
fn inside_ignoring_case(root: &Path, base: &Path) -> bool {
    let fold = |c: Component<'_>| c.as_os_str().to_string_lossy().to_lowercase();
    let mut r = root.components();
    base.components()
        .all(|b| r.next().is_some_and(|c| fold(c) == fold(b)))
}

/// The incidents folder under the engine data root, or None when there is no valid root.
pub fn incident_dir(data_root: Option<&str>, home: impl HomeArg) -> Option<PathBuf> {
    engine_data_root(data_root, home).map(|r| r.join("incidents"))
}

// ---- writing ----------------------------------------------------------------------------------

fn stored_events(events: &[IncidentEvent], home: Option<&str>) -> Vec<IncidentEvent> {
    let start = events.len().saturating_sub(EVENTS_MAX);
    events[start..]
        .iter()
        .map(|e| IncidentEvent {
            at: e.at,
            what: utf16_head(&redact(&e.what, home), TEXT_MAX),
        })
        .collect()
}

fn stored_input(i: &IncidentInput) -> StoredInput {
    let home = i.home.as_deref();
    let r = |s: &str, max: usize| utf16_head(&redact(s, home), max);
    StoredInput {
        kind: i.kind,
        outcome: i.outcome,
        product: r(&i.product, NAME_MAX),
        version: r(&i.version, NAME_MAX),
        platform: r(&i.platform, NAME_MAX),
        arch: r(&i.arch, NAME_MAX),
        summary: r(&i.summary, TEXT_MAX),
        events: stored_events(&i.events, home),
        processes: i.processes.as_ref().filter(|p| !p.is_empty()).map(|ps| {
            ps.iter()
                .take(PROCESSES_MAX)
                .map(|p| IncidentProcess {
                    pid: p.pid.max(0),
                    name: r(&p.name, NAME_MAX),
                    role: r(&p.role, NAME_MAX),
                    started_at: p
                        .started_at
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| r(s, NAME_MAX)),
                    action: p.action,
                })
                .collect()
        }),
        logs: i.logs.as_ref().filter(|l| !l.is_empty()).map(|ls| {
            ls.iter()
                .take(LOGS_MAX)
                .map(|l| IncidentLog {
                    name: r(&l.name, NAME_MAX),
                    text: utf16_tail(&redact(&strip_diagnostics(&l.text), home), LOG_TAIL_CHARS),
                })
                .collect()
        }),
        home: None,
    }
}

fn atomic_write(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    crate::jsutil::write_private(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "JSON numbers are JS Numbers (f64); ms timestamps and pids are far below 2^53"
)]
fn record_json(rec: &StoredRecord) -> String {
    let s = |x: &str| Json::Str(x.to_string());
    let i = &rec.input;
    let mut input: Vec<(&'static str, Json)> = vec![
        ("kind", s(i.kind.as_str())),
        ("outcome", s(i.outcome.as_str())),
        ("product", s(&i.product)),
        ("version", s(&i.version)),
        ("platform", s(&i.platform)),
        ("arch", s(&i.arch)),
        ("summary", s(&i.summary)),
        (
            "events",
            Json::Arr(
                i.events
                    .iter()
                    .map(|e| Json::Obj(vec![("at", Json::Num(e.at as f64)), ("what", s(&e.what))]))
                    .collect(),
            ),
        ),
    ];
    if let Some(ps) = &i.processes {
        input.push((
            "processes",
            Json::Arr(
                ps.iter()
                    .map(|p| {
                        let mut o = vec![
                            ("pid", Json::Num(p.pid as f64)),
                            ("name", s(&p.name)),
                            ("role", s(&p.role)),
                        ];
                        if let Some(st) = &p.started_at {
                            o.push(("startedAt", s(st)));
                        }
                        o.push(("action", s(p.action.as_str())));
                        Json::Obj(o)
                    })
                    .collect(),
            ),
        ));
    }
    if let Some(ls) = &i.logs {
        input.push((
            "logs",
            Json::Arr(
                ls.iter()
                    .map(|l| Json::Obj(vec![("name", s(&l.name)), ("text", s(&l.text))]))
                    .collect(),
            ),
        ));
    }
    Json::Obj(vec![
        ("v", Json::Num(1.0)),
        ("id", s(&rec.id)),
        ("createdAt", Json::Num(rec.created_at as f64)),
        ("seen", Json::Bool(rec.seen)),
        ("input", Json::Obj(input)),
    ])
    .pretty()
}

fn persist(dir: &Path, rec: &StoredRecord) -> std::io::Result<IncidentMeta> {
    std::fs::create_dir_all(dir)?;
    let inc = build_incident(&rec.input, rec.created_at, math_random, Some(&rec.id));
    atomic_write(&dir.join(format!("{}.md", rec.id)), &inc.markdown)?;
    atomic_write(&dir.join(format!("{}.json", rec.id)), &record_json(rec))?;
    Ok(meta_of(dir, rec))
}

// ---- reading: validate, then rebuild ----------------------------------------------------------

fn is_text(v: Option<&Value>, max: usize) -> Option<String> {
    v?.as_str()
        .filter(|s| utf16_len(s) <= max)
        .map(str::to_string)
}

fn is_time(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|n| n.is_finite())
}

fn parse_list<T>(v: &Value, max: usize, parse: impl Fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    let a = v.as_array().filter(|a| a.len() <= max)?;
    a.iter().map(parse).collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "TS keeps a finite JS number; Rust stores i64, so `as` truncates toward zero and saturates"
)]
fn parse_event(v: &Value) -> Option<IncidentEvent> {
    if !v.is_object() {
        return None;
    }
    Some(IncidentEvent {
        at: is_time(v.get("at"))? as i64,
        what: is_text(v.get("what"), TEXT_MAX)?,
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "TS keeps a finite JS number; Rust stores i64, so `as` truncates toward zero and saturates"
)]
fn parse_process(v: &Value) -> Option<IncidentProcess> {
    if !v.is_object() {
        return None;
    }
    let pid = v
        .get("pid")?
        .as_f64()
        .filter(|p| p.fract() == 0.0 && *p >= 0.0)?;
    let name = is_text(v.get("name"), NAME_MAX)?;
    let role = is_text(v.get("role"), NAME_MAX)?;
    let started_at = match v.get("startedAt") {
        None => None,
        Some(s) => Some(is_text(Some(s), NAME_MAX)?),
    };
    let action: IncidentProcessAction = v.get("action")?.as_str()?.parse().ok()?;
    Some(IncidentProcess {
        pid: pid as i64,
        name,
        role,
        started_at,
        action,
    })
}

fn parse_log(v: &Value) -> Option<IncidentLog> {
    if !v.is_object() {
        return None;
    }
    Some(IncidentLog {
        name: is_text(v.get("name"), NAME_MAX)?,
        text: is_text(v.get("text"), LOG_TAIL_CHARS)?,
    })
}

fn parse_input(v: &Value) -> Option<StoredInput> {
    if !v.is_object() {
        return None;
    }
    let kind: IncidentKind = v.get("kind")?.as_str()?.parse().ok()?;
    let outcome: IncidentOutcome = v.get("outcome")?.as_str()?.parse().ok()?;
    let product = is_text(v.get("product"), NAME_MAX)?;
    let version = is_text(v.get("version"), NAME_MAX)?;
    let platform = is_text(v.get("platform"), NAME_MAX)?;
    let arch = is_text(v.get("arch"), NAME_MAX)?;
    let summary = is_text(v.get("summary"), TEXT_MAX)?;
    let events = parse_list(v.get("events")?, EVENTS_MAX, parse_event)?;
    let processes = match v.get("processes") {
        None => None,
        Some(p) => Some(parse_list(p, PROCESSES_MAX, parse_process)?),
    };
    let logs = match v.get("logs") {
        None => None,
        Some(l) => Some(parse_list(l, LOGS_MAX, parse_log)?),
    };
    Some(StoredInput {
        kind,
        outcome,
        product,
        version,
        platform,
        arch,
        summary,
        events,
        processes,
        logs,
        home: None,
    })
}

fn id_shape(id: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    #[expect(
        clippy::unwrap_used,
        reason = "constant regex that is known to compile"
    )]
    R.get_or_init(|| Regex::new("^[0-9TZ]+-[0-9a-z]{4}$").unwrap())
        .is_match(id)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "TS keeps a finite JS number; Rust stores i64, so `as` truncates toward zero and saturates"
)]
fn read_record(dir: &Path, id: &str) -> Option<StoredRecord> {
    let bytes = std::fs::read(dir.join(format!("{id}.json"))).ok()?;
    let raw = Value::parse(&String::from_utf8_lossy(&bytes)).ok()?;
    if !raw.is_object()
        || raw.get("v")?.as_f64() != Some(1.0)
        || raw.get("id")?.as_str() != Some(id)
    {
        return None;
    }
    let created_at = is_time(raw.get("createdAt"))? as i64;
    let seen = raw.get("seen")?.as_bool()?;
    let input = parse_input(raw.get("input")?)?;
    Some(StoredRecord {
        id: id.to_string(),
        created_at,
        seen,
        input,
    })
}

fn meta_of(dir: &Path, rec: &StoredRecord) -> IncidentMeta {
    let inc = build_incident(&rec.input, rec.created_at, math_random, Some(&rec.id));
    IncidentMeta {
        id: rec.id.clone(),
        created_at: rec.created_at,
        kind: inc.kind,
        outcome: inc.outcome,
        issue_title: inc.issue_title,
        issue_body: inc.issue_body,
        report_path: dir.join(format!("{}.md", rec.id)),
        seen: rec.seen,
        input: rec.input.clone(),
    }
}

// ---- API --------------------------------------------------------------------------------------

/// Record a new incident, redacted before anything touches disk. None if nothing could be written.
pub fn record_incident(
    input: &IncidentInput,
    dir: Option<&Path>,
    now: i64,
) -> Option<IncidentMeta> {
    let dir = dir?;
    let rec = StoredRecord {
        id: incident_id(now, math_random),
        created_at: now,
        seen: false,
        input: stored_input(input),
    };
    let meta = persist(dir, &rec).ok()?;
    prune_incidents(dir, &mut list_incidents(Some(dir)));
    Some(meta)
}

/// Every valid incident, newest first.
pub fn list_incidents(dir: Option<&Path>) -> Vec<IncidentMeta> {
    let Some(dir) = dir else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // ponytail: directory order is OS-defined in node; sorted by name here for determinism.
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    let mut out: Vec<IncidentMeta> = Vec::new();
    for name in names {
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if !id_shape(id) {
            continue;
        }
        if let Some(rec) = read_record(dir, id) {
            out.push(meta_of(dir, &rec));
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.created_at));
    out
}

/// Read and validate one incident record; None when missing or invalid.
pub fn read_incident(id: &str, dir: Option<&Path>) -> Option<IncidentMeta> {
    let dir = dir.filter(|_| id_shape(id))?;
    read_record(dir, id).map(|r| meta_of(dir, &r))
}

/// The full report, rebuilt from the validated record.
pub fn incident_report(id: &str, dir: Option<&Path>) -> Option<String> {
    let dir = dir.filter(|_| id_shape(id))?;
    let rec = read_record(dir, id)?;
    Some(build_incident(&rec.input, rec.created_at, math_random, Some(&rec.id)).markdown)
}

/// Mark an incident seen; false when it could not be read or written.
pub fn mark_incident_seen(id: &str, dir: Option<&Path>) -> bool {
    let Some(dir) = dir.filter(|_| id_shape(id)) else {
        return false;
    };
    let Some(mut rec) = read_record(dir, id) else {
        return false;
    };
    rec.seen = true;
    atomic_write(&dir.join(format!("{id}.json")), &record_json(&rec)).is_ok()
}

/// Settle an incident's outcome and append events, rebuilding the report under the same id.
#[expect(
    clippy::needless_pass_by_value,
    reason = "public API takes `home` by value like the TS optional arg"
)]
pub fn update_incident(
    id: &str,
    patch: &IncidentPatch,
    dir: Option<&Path>,
    home: impl HomeArg,
) -> Option<IncidentMeta> {
    let dir = dir.filter(|_| id_shape(id))?;
    let mut rec = read_record(dir, id)?;
    let home_s = home.home().map_or_else(os_home, str::to_string);
    let home = Some(home_s.as_str());
    let mut events = rec.input.events.clone();
    events.extend(stored_events(patch.events.as_deref().unwrap_or(&[]), home));
    let start = events.len().saturating_sub(EVENTS_MAX);
    rec.input.events = events.split_off(start);
    rec.input.outcome = patch.outcome;
    if let Some(s) = &patch.summary {
        rec.input.summary = utf16_head(&redact(s, home), TEXT_MAX);
    }
    persist(dir, &rec).ok()
}

/// Delete what `listed`, the [`list_incidents`] of `dir`, has beyond the newest [`INCIDENT_KEEP`], and drop it from
/// `listed`. Only those records are touched: one written since the folder was read stays. A file that cannot be
/// deleted is left.
pub fn prune_incidents(dir: &Path, listed: &mut Vec<IncidentMeta>) {
    for old in listed.drain(listed.len().min(INCIDENT_KEEP)..) {
        for ext in [".json", ".md"] {
            let _ = std::fs::remove_file(dir.join(format!("{}{ext}", old.id)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{data_root_under, inside_ignoring_case};
    use std::path::Path;

    #[test]
    fn with_no_home_folder_there_is_no_data_root() {
        let root = std::env::temp_dir();
        let root = root.to_str().expect("utf-8");
        assert_eq!(data_root_under(root, None), None);
        assert!(data_root_under(root, Some(Path::new("/home/someone"))).is_some());
    }

    #[test]
    fn inside_ignoring_case_matches_whole_components() {
        let base = Path::new("/Users/bob/.omp");
        assert!(inside_ignoring_case(
            Path::new("/Users/Bob/.OMP/data"),
            base
        ));
        assert!(!inside_ignoring_case(Path::new("/Users/bob/.ompx"), base));
        assert!(!inside_ignoring_case(Path::new("/Users/bob"), base));
    }
}
