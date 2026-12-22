// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/subagent_activity.ts` (P-TASK.5, ADR-0180): live subagent activity for the
//! delegation card, read from omp's per-subtask transcripts in the parent session's artifacts dir.
//! Read-only, path-confined, corrupt-tolerant, bounded.
use crate::util::{
    collapse_ws, is_js_ws, js_string, js_trim, len_utf16, slice_utf16, tail_utf16, truthy,
};
use serde_json::Value;

/// Filesystem access used to read subtask transcripts; swappable for tests.
pub trait SubagentIo {
    /// Whether the path exists.
    fn exists(&self, p: &str) -> bool;
    /// Read the file as UTF-8 text.
    ///
    /// # Errors
    /// Returns the I/O error when the file cannot be read.
    fn read_text(&self, p: &str) -> std::io::Result<String>;
    /// List the entry names of a directory, sorted.
    ///
    /// # Errors
    /// Returns the I/O error when the directory cannot be read.
    fn list(&self, dir: &str) -> std::io::Result<Vec<String>>;
    /// Modification time in epoch milliseconds, or 0 when unknown.
    fn mtime(&self, p: &str) -> f64;
    /// File size in bytes, or 0 when unknown.
    fn size(&self, p: &str) -> u64;
}

/// `SubagentIo` over `std::fs`, mirroring Node's `existsSync`/`readFileSync(utf8)`/`readdirSync`/`statSync`.
#[derive(Debug)]
pub struct RealIo;

impl SubagentIo for RealIo {
    fn exists(&self, p: &str) -> bool {
        std::path::Path::new(p).exists()
    }
    fn read_text(&self, p: &str) -> std::io::Result<String> {
        // Node's utf8 decode replaces invalid sequences with U+FFFD instead of failing.
        let bytes = std::fs::read(p)?;
        Ok(match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        })
    }
    fn list(&self, dir: &str) -> std::io::Result<Vec<String>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir)? {
            out.push(e?.file_name().to_string_lossy().into_owned());
        }
        out.sort(); // libuv scandir sorts with strcmp
        Ok(out)
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "mirrors JS number mtimeMs; seconds since epoch fit f64 exactly in practice"
    )]
    fn mtime(&self, p: &str) -> f64 {
        let Ok(t) = std::fs::metadata(p).and_then(|m| m.modified()) else {
            return 0.0;
        };
        let ms =
            |d: std::time::Duration| d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6;
        match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => ms(d),
            Err(e) => -ms(e.duration()),
        }
    }
    fn size(&self, p: &str) -> u64 {
        std::fs::metadata(p).map_or(0, |m| m.len())
    }
}

/// Kind of one activity step.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TS step kinds; adding non_exhaustive changes the pub API"
)]
pub enum StepKind {
    /// Model reasoning.
    Thinking,
    /// A tool call.
    Tool,
    /// Assistant text.
    Text,
}

impl StepKind {
    /// The TS string form of the kind.
    pub fn as_str(self) -> &'static str {
        match self {
            StepKind::Thinking => "thinking",
            StepKind::Tool => "tool",
            StepKind::Text => "text",
        }
    }
}

/// One step of subagent activity.
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentStep {
    /// Step kind.
    pub kind: StepKind,
    /// Tool name for a tool step.
    pub tool: Option<String>,
    /// Display label, capped.
    pub label: String,
}

/// Activity view of one subagent run.
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentRun {
    /// Subtask name.
    pub name: String,
    /// Whether the run finished.
    pub done: bool,
    /// Last write time in epoch milliseconds.
    pub last_at: f64,
    /// Start time in epoch milliseconds.
    pub started_at: f64,
    /// End time in epoch milliseconds.
    pub ended_at: f64,
    /// Trimmed assignment text.
    pub assignment: String,
    /// Model id, when recorded.
    pub model: Option<String>,
    /// Number of tool calls.
    pub tools: usize,
    /// Most recent steps, bounded.
    pub steps: Vec<SubagentStep>,
}

/// Parsed contents of one subtask transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedTranscript {
    /// Trimmed assignment text.
    pub assignment: String,
    /// Model id, when recorded.
    pub model: Option<String>,
    /// Number of tool calls.
    pub tools: usize,
    /// Most recent steps, bounded.
    pub steps: Vec<SubagentStep>,
}

/// Liveness summary of the subtask transcripts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    /// Latest transcript write time in epoch milliseconds.
    pub last_write_at: f64,
    /// Number of live runs.
    pub live: usize,
}

/// Maximum steps kept per run.
pub const STEP_CAP: usize = 12;
const LABEL_CAP: usize = 180;
const ASSIGN_CAP: usize = 240;
/// Transcripts grow with tool results; only the tail matters (UTF-16 units, as the TS `text.length`).
const TAIL_BYTES: usize = 2 * 1024 * 1024;

/// The subtask artifacts dir: the parent session file minus its `.jsonl` (case-insensitive) extension.
pub fn subagent_artifacts_dir(session_file: Option<&str>) -> Option<String> {
    let f = session_file.filter(|f| !f.is_empty())?;
    let cut = f.len().checked_sub(6)?;
    let ext = f.get(cut..)?;
    ext.eq_ignore_ascii_case(".jsonl")
        .then(|| f[..cut].to_string())
}

/// `String(s).replace(/\s+/g, " ").trim()`, clipped to `n` UTF-16 units with a trailing ellipsis.
fn clip(s: &str, n: usize) -> String {
    let c = collapse_ws(s);
    let t = js_trim(&c);
    if len_utf16(t) > n {
        format!("{}\u{2026}", slice_utf16(t, n.saturating_sub(1)))
    } else {
        t.to_string()
    }
}

/// `String(v ?? "")`.
fn js_string_or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_string(v),
    }
}

/// `/(\S)\1{63,}/u.exec(text)`: the first run of one non-whitespace char repeated 64+ times, as
/// (char, match length in UTF-16 units).
fn degenerate_run(text: &str) -> Option<(char, usize)> {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let mut count = 1usize;
        while chars.peek() == Some(&c) {
            chars.next();
            count += 1;
        }
        if count >= 64 && !is_js_ws(c) {
            return Some((c, count * c.len_utf16()));
        }
    }
    None
}

/// `n.toLocaleString("en-US")` for a non-negative integer.
fn thousands(n: usize) -> String {
    let d = n.to_string();
    let mut out = String::with_capacity(d.len() + d.len() / 3);
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn prose_label(text: &str) -> String {
    if let Some((c, len)) = degenerate_run(text) {
        return format!(
            "model output degenerated (\"{c}\" repeated {} times)",
            thousands(len)
        );
    }
    clip(text, LABEL_CAP)
}

/// A JS array-index key ("0".."4294967294", canonical form): `Object.values` visits these first, ascending.
fn array_index(k: &str) -> Option<u32> {
    if k.is_empty() || (k.len() > 1 && k.starts_with('0')) || !k.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    k.parse::<u32>().ok().filter(|&n| n != u32::MAX)
}

fn tool_label(args: Option<&Value>) -> String {
    let nonblank = |v: &Value| v.as_str().is_some_and(|s| !js_trim(s).is_empty());
    let first_str = match args {
        Some(Value::Object(m)) => {
            for k in [
                "i",
                "_i",
                "path",
                "file_path",
                "command",
                "url",
                "pattern",
                "query",
                "title",
            ] {
                if let Some(s) = m.get(k).filter(|v| nonblank(v)).and_then(Value::as_str) {
                    return clip(s, 120);
                }
            }
            let mut idx: Vec<(u32, &Value)> = m
                .iter()
                .filter_map(|(k, v)| array_index(k).map(|i| (i, v)))
                .collect();
            idx.sort_by_key(|&(i, _)| i);
            idx.into_iter()
                .map(|(_, v)| v)
                .chain(
                    m.iter()
                        .filter(|(k, _)| array_index(k).is_none())
                        .map(|(_, v)| v),
                )
                .find(|v| nonblank(v))
                .and_then(Value::as_str)
        }
        Some(Value::Array(a)) => a.iter().find(|v| nonblank(v)).and_then(Value::as_str),
        _ => return String::new(),
    };
    clip(first_str.unwrap_or(""), 120)
}

/// Strips `/^Complete the assignment below, thoroughly:\s*/i`, then clips.
fn trim_assignment(text: &str) -> String {
    const PRE: &str = "Complete the assignment below, thoroughly:";
    let rest = match text.get(..PRE.len()) {
        Some(head) if head.eq_ignore_ascii_case(PRE) => {
            text[PRE.len()..].trim_start_matches(is_js_ws)
        }
        _ => text,
    };
    clip(rest, ASSIGN_CAP)
}

/// Parse one subtask transcript into the bounded activity view. Corrupt-tolerant per line.
///
/// # Panics
/// Panics where the TS throws (a `null` JSON line; a non-string truthy assignment `text`); use
/// [`try_parse_subagent_transcript`] for the non-panicking form.
pub fn parse_subagent_transcript(jsonl: &str, max_steps: usize) -> ParsedTranscript {
    try_parse_subagent_transcript(jsonl, max_steps)
        .expect("TypeError: transcript line the TS parser throws on")
}

/// `None` exactly where the TS `parseSubagentTranscript` throws.
pub fn try_parse_subagent_transcript(jsonl: &str, max_steps: usize) -> Option<ParsedTranscript> {
    let mut assignment = String::new();
    let mut model = None;
    let mut tools = 0usize;
    let mut steps: Vec<SubagentStep> = Vec::new();
    let mut push = |s: SubagentStep| {
        if !s.label.is_empty() {
            steps.push(s);
            if steps.len() > max_steps {
                steps.remove(0);
            }
        }
    };
    for ln in jsonl.split('\n') {
        if js_trim(ln).is_empty() {
            continue;
        }
        let Ok(o) = serde_json::from_str::<Value>(ln) else {
            continue;
        }; // torn/corrupt line
        if o.is_null() {
            return None; // `null.type` throws
        }
        let ty = o.get("type");
        if ty.and_then(Value::as_str) == Some("model_change")
            && let Some(m) = o.get("model").and_then(Value::as_str)
        {
            model = Some(m.to_string());
            continue;
        }
        if ty.and_then(Value::as_str) != Some("message") {
            continue;
        }
        let Some(msg) = o.get("message").filter(|m| truthy(m)) else {
            continue;
        };
        let role = msg.get("role");
        let Some(content) = msg.get("content").and_then(Value::as_array) else {
            continue;
        };
        if role.and_then(Value::as_str) == Some("user") && assignment.is_empty() {
            let t = content
                .iter()
                .find(|c| c.get("type").and_then(Value::as_str) == Some("text"));
            if let Some(text) = t.and_then(|t| t.get("text")).filter(|v| truthy(v)) {
                assignment = trim_assignment(text.as_str()?); // non-string `.replace` throws
            }
            continue;
        }
        if role.and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        for c in content {
            match c.get("type").and_then(Value::as_str) {
                Some("thinking") => {
                    if let Some(v) = c.get("thinking").filter(|v| truthy(v)) {
                        push(SubagentStep {
                            kind: StepKind::Thinking,
                            tool: None,
                            label: prose_label(&js_string(v)),
                        });
                    }
                }
                Some("toolCall") => {
                    tools += 1;
                    let name = c.get("name");
                    let tool = clip(&js_string_or_empty(name), 30);
                    let mut label = tool_label(c.get("arguments"));
                    if label.is_empty() && name.and_then(Value::as_str) == Some("yield") {
                        label = "result".into();
                    }
                    let tool = if tool.is_empty() { "tool".into() } else { tool };
                    push(SubagentStep {
                        kind: StepKind::Tool,
                        tool: Some(tool),
                        label,
                    });
                }
                Some("text") => {
                    if let Some(v) = c.get("text").filter(|v| truthy(v)) {
                        push(SubagentStep {
                            kind: StepKind::Text,
                            tool: None,
                            label: prose_label(&js_string(v)),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    Some(ParsedTranscript {
        assignment,
        model,
        tools,
        steps,
    })
}

/// When the run began: omp's `session` header line timestamp (ms) among the first 8 lines of the
/// first 16 KiB (UTF-16 units). 0 when absent or unparsable.
pub fn transcript_started_at(jsonl: &str) -> f64 {
    for ln in slice_utf16(jsonl, 16 * 1024).split('\n').take(8) {
        if !ln.contains("\"session\"") {
            continue;
        }
        let Ok(o) = serde_json::from_str::<Value>(ln) else {
            continue;
        };
        if o.get("type").and_then(Value::as_str) != Some("session") {
            continue;
        }
        let Some(ts) = o.get("timestamp").and_then(Value::as_str) else {
            continue;
        };
        return date_parse(ts).filter(|t| t.is_finite()).unwrap_or(0.0);
    }
    0.0
}

/// `Math.max` (NaN-propagating).
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// Cheap liveness read of a parent's subagent runs written since `since`: newest transcript write and
/// how many runs have no result file yet. Missing dir / unreadable: nothing.
pub fn subagent_pulse(session_file: Option<&str>, since: f64, io: &dyn SubagentIo) -> Pulse {
    let none = Pulse {
        last_write_at: 0.0,
        live: 0,
    };
    let Some(dir) = subagent_artifacts_dir(session_file) else {
        return none;
    };
    if !io.exists(&dir) {
        return none;
    }
    let Ok(entries) = io.list(&dir) else {
        return none;
    };
    let mut last_write_at = 0.0;
    let mut live = 0;
    for f in &entries {
        let Some(stem) = f.strip_suffix(".jsonl") else {
            continue;
        };
        let at = io.mtime(&format!("{dir}/{f}"));
        if at < since {
            continue;
        }
        last_write_at = js_max(last_write_at, at);
        if !io.exists(&format!("{dir}/{stem}.md")) {
            live += 1;
        }
    }
    Pulse {
        last_write_at,
        live,
    }
}

/// The live/finished subagent runs behind a parent session file, sorted by name. Missing dir: [].
pub fn list_subagent_runs(session_file: Option<&str>, io: &dyn SubagentIo) -> Vec<SubagentRun> {
    let Some(dir) = subagent_artifacts_dir(session_file) else {
        return Vec::new();
    };
    if !io.exists(&dir) {
        return Vec::new();
    }
    let Ok(entries) = io.list(&dir) else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    for f in &entries {
        let Some(name) = f.strip_suffix(".jsonl") else {
            continue;
        };
        let file = format!("{dir}/{f}");
        // Unreadable transcript (or one the TS parser throws on): skip the run, never the list.
        let Ok(full) = io.read_text(&file) else {
            continue;
        };
        let started_at = transcript_started_at(&full); // before the tail cut: the header is at the top
        let mut text = full.as_str();
        if io.size(&file) > u64::try_from(TAIL_BYTES).unwrap_or(u64::MAX)
            && len_utf16(text) > TAIL_BYTES
        {
            text = tail_utf16(text, TAIL_BYTES);
            text = text.find('\n').map_or(text, |i| &text[i + 1..]);
        }
        let Some(parsed) = try_parse_subagent_transcript(text, STEP_CAP) else {
            continue;
        };
        let md = format!("{dir}/{name}.md");
        let done = io.exists(&md);
        runs.push(SubagentRun {
            name: name.to_string(),
            done,
            last_at: io.mtime(&file),
            started_at,
            ended_at: if done { io.mtime(&md) } else { 0.0 },
            assignment: parsed.assignment,
            model: parsed.model,
            tools: parsed.tools,
            steps: parsed.steps,
        });
    }
    runs.sort_by(|a, b| a.name.cmp(&b.name)); // API.md: byte-wise (TS localeCompare)
    runs
}

/// A finished run's report (`<name>.md`), keeping its last `max_chars` UTF-16 units. A name holding a
/// path separator or `..` reads nothing. None when unfinished, unreadable, or refused.
pub fn read_subagent_result(
    session_file: Option<&str>,
    name: &str,
    max_chars: usize,
    io: &dyn SubagentIo,
) -> Option<String> {
    let dir = subagent_artifacts_dir(session_file)?;
    if name.is_empty() || name.contains(['\\', '/']) || name.contains("..") {
        return None;
    }
    let md = format!("{dir}/{name}.md");
    if !io.exists(&md) {
        return None;
    }
    let text = io.read_text(&md).ok()?;
    Some(if len_utf16(&text) > max_chars {
        tail_utf16(&text, max_chars).to_string()
    } else {
        text
    })
}

/// `Date.parse` for ISO 8601 forms only: `[+-YY]YYYY[-MM[-DD]]` (UTC) and
/// `...THH:MM[:SS[.f+]](Z|+hh:mm|-hh:mm)`. Local-time forms (no offset on a date-time) and every
/// non-ISO format return None (TS would give a local-time or implementation-specific value).
#[expect(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "compact date arithmetic port; names follow the civil-from-days algorithm"
)]
fn date_parse(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let num = |i: &mut usize, n: usize| -> Option<i64> {
        let d = b.get(*i..*i + n)?;
        if !d.iter().all(u8::is_ascii_digit) {
            return None;
        }
        *i += n;
        Some(d.iter().fold(0i64, |a, &c| a * 10 + i64::from(c - b'0')))
    };
    let year = match b.first()? {
        b'+' | b'-' => {
            let neg = b[0] == b'-';
            i = 1;
            let y = num(&mut i, 6)?;
            if neg && y == 0 {
                return None;
            }
            if neg { -y } else { y }
        }
        _ => num(&mut i, 4)?,
    };
    let (mut month, mut day) = (1, 1);
    if b.get(i) == Some(&b'-') {
        i += 1;
        month = num(&mut i, 2)?;
        if b.get(i) == Some(&b'-') {
            i += 1;
            day = num(&mut i, 2)?;
        }
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let dim = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&month) {
        return None;
    }
    if day < 1 || day > dim[usize::try_from(month - 1).ok()?] {
        return None;
    }
    let (mut h, mut mi, mut sec, mut ms, mut off) = (0i64, 0i64, 0i64, 0i64, 0i64);
    if b.get(i) == Some(&b'T') {
        i += 1;
        h = num(&mut i, 2)?;
        if b.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        mi = num(&mut i, 2)?;
        if b.get(i) == Some(&b':') {
            i += 1;
            sec = num(&mut i, 2)?;
            if b.get(i) == Some(&b'.') {
                i += 1;
                let start = i;
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let mut frac = b[start..i.min(start + 3)]
                    .iter()
                    .fold(0i64, |a, &c| a * 10 + i64::from(c - b'0'));
                for _ in (i - start)..3 {
                    frac *= 10;
                }
                ms = frac;
            }
        }
        if mi > 59 || sec > 59 || h > 24 || (h == 24 && (mi | sec | ms) != 0) {
            return None;
        }
        match b.get(i)? {
            b'Z' => i += 1,
            &sign @ (b'+' | b'-') => {
                i += 1;
                let oh = num(&mut i, 2)?;
                if b.get(i) != Some(&b':') {
                    return None;
                }
                i += 1;
                let om = num(&mut i, 2)?;
                if oh > 23 || om > 59 {
                    return None;
                }
                off = (oh * 60 + om) * 60_000 * if sign == b'-' { -1 } else { 1 };
            }
            _ => return None,
        }
    }
    if i != b.len() {
        return None;
    }
    // days_from_civil (Howard Hinnant)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "JS Date time value is a number; result is range-checked to 8.64e15 below"
    )]
    let t = (days * 86_400_000 + h * 3_600_000 + mi * 60_000 + sec * 1000 + ms - off) as f64;
    (t.abs() <= 8.64e15).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_check() {
        assert_eq!(date_parse("1970-01-01"), Some(0.0));
        assert_eq!(
            date_parse("2024-03-01T12:30:15.5Z"),
            Some(1_709_296_215_500.0)
        );
        assert_eq!(
            date_parse("2024-03-01T14:30:15+02:00"),
            Some(1_709_296_215_000.0)
        );
        assert_eq!(date_parse("2024-02-30"), None);
        assert_eq!(date_parse("2024-03-01T12:30:15"), None);
        assert_eq!(thousands(4096), "4,096");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(64), "64");
        let bang = "!".repeat(100);
        assert_eq!(
            prose_label(&format!("ok {bang}")),
            "model output degenerated (\"!\" repeated 100 times)"
        );
        assert_eq!(
            trim_assignment("complete THE assignment below, thoroughly:\n\n  do x"),
            "do x"
        );
        assert_eq!(
            subagent_artifacts_dir(Some("/a/b.JSONL")),
            Some("/a/b".into())
        );
        assert_eq!(subagent_artifacts_dir(Some("/a/b.json")), None);
        let a: Value = serde_json::json!({"z": " ", "b": "late", "2": "two", "1": " "});
        assert_eq!(tool_label(Some(&a)), "two");
    }
}
