// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/session_steps.ts`: GUI-owned per-session agent activity sidecar
//! (`<dir>/<sid>.jsonl`, append-only). Turn ordinals and buffered thinking are process-global.
//! Lengths and caps count UTF-16 code units, as the TS.
use crate::util::{home_dir, js_num, js_number, js_string, js_trim, len_utf16, slice_utf16};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Max UTF-16 units of buffered thinking per turn.
pub const THINK_CAP: usize = 20_000;
/// Max tool/fail steps recorded per turn.
pub const STEP_CAP: usize = 400;
const DETAIL_CAP: usize = 4_000;
const FIELD_CAP: usize = 600;

/// One recorded tool call.
#[derive(Clone, Debug, PartialEq)]
pub struct StepTool {
    /// Tool name.
    pub name: String,
    /// Short detail.
    pub detail: String,
}

/// One recorded failed (non-quarantine) block.
#[derive(Clone, Debug, PartialEq)]
pub struct StepFail {
    /// Tool that failed.
    pub tool: String,
    /// Why it failed.
    pub reason: String,
    /// Command, if any.
    pub command: Option<String>,
    /// Extra detail, if any.
    pub detail: Option<String>,
}

/// The restored activity of one turn.
#[derive(Clone, Debug, PartialEq)]
pub struct RestoredTurn {
    /// Turn ordinal (1-based).
    pub turn: u64,
    /// Buffered thinking text.
    pub thinking: String,
    /// Whether thinking hit the cap.
    pub thinking_truncated: bool,
    /// Tool calls in order.
    pub tools: Vec<StepTool>,
    /// Failures in order.
    pub fails: Vec<StepFail>,
}

/// The subset of a `ChatEvent` the recorder reads.
#[derive(Clone, Debug, Default)]
pub struct StepEventLike {
    /// Event `type`.
    pub event_type: String,
    /// Thinking text.
    pub text: Option<String>,
    /// Tool name.
    pub name: Option<String>,
    /// Tool or failure detail.
    pub detail: Option<String>,
    /// Blocked tool.
    pub tool: Option<String>,
    /// Block reason.
    pub reason: Option<String>,
    /// Blocked command.
    pub command: Option<String>,
    /// Whether the block was a quarantine.
    pub quarantined: Option<bool>,
}

/// JSON.stringify of a number (non-finite -> null).
fn json_num(x: f64) -> String {
    if x.is_finite() {
        js_num(x)
    } else {
        "null".into()
    }
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// `String(s ?? "").slice(0, n)` for a JSON field.
fn cap_val(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => return String::new(),
        Some(Value::Number(x)) => js_num(x.as_f64().unwrap_or(f64::NAN)),
        Some(v) => js_string(v),
    };
    slice_utf16(&s, n).to_string()
}

fn cap(s: Option<&str>, n: usize) -> String {
    slice_utf16(s.unwrap_or(""), n).to_string()
}

fn nonempty_str(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// Fold returning each turn with its exact JS number.
#[expect(
    clippy::many_single_char_names,
    reason = "short names mirror the TS fold"
)]
fn fold_inner<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<(f64, RestoredTurn)> {
    // (turn, JS length of thinking, group)
    let mut groups: Vec<(f64, usize, RestoredTurn)> = Vec::new();
    let mut idx: HashMap<u64, usize> = HashMap::new();
    for line in lines {
        if js_trim(line).is_empty() {
            continue;
        }
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let t = o.get("turn").map_or(f64::NAN, js_number);
        if !(t.is_finite() && t.fract() == 0.0 && t >= 1.0) {
            continue;
        }
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "t is a finite integer >= 1; `as` saturates huge values, matching the TS number"
        )]
        let i = *idx.entry(t.to_bits()).or_insert_with(|| {
            groups.push((
                t,
                0,
                RestoredTurn {
                    turn: t as u64,
                    thinking: String::new(),
                    thinking_truncated: false,
                    tools: vec![],
                    fails: vec![],
                },
            ));
            groups.len() - 1
        });
        let (_, units, g) = &mut groups[i];
        let k = o.get("k").and_then(Value::as_str);
        let steps = g.tools.len() + g.fails.len();
        match (k, o.get("text")) {
            (Some("think"), Some(Value::String(text))) => {
                let room = THINK_CAP.saturating_sub(*units);
                if room == 0 {
                    g.thinking_truncated = true;
                    continue;
                }
                let tl = len_utf16(text);
                if tl > room {
                    g.thinking.push_str(slice_utf16(text, room));
                    *units += room;
                    g.thinking_truncated = true;
                } else {
                    g.thinking.push_str(text);
                    *units += tl;
                }
                if o.get("over") == Some(&Value::Bool(true)) {
                    g.thinking_truncated = true;
                }
            }
            _ if k == Some("tool") && steps < STEP_CAP => {
                let name = cap_val(o.get("name"), FIELD_CAP);
                g.tools.push(StepTool {
                    name: if name.is_empty() { "tool".into() } else { name },
                    detail: cap_val(o.get("detail"), FIELD_CAP),
                });
            }
            _ if k == Some("fail") && steps < STEP_CAP => {
                let tool = cap_val(o.get("tool"), FIELD_CAP);
                g.fails.push(StepFail {
                    tool: if tool.is_empty() { "tool".into() } else { tool },
                    reason: cap_val(o.get("reason"), FIELD_CAP),
                    command: nonempty_str(o.get("command")).map(|s| cap(Some(s), FIELD_CAP)),
                    detail: nonempty_str(o.get("detail")).map(|s| cap(Some(s), DETAIL_CAP)),
                });
            }
            _ => {}
        }
    }
    let mut out: Vec<(f64, RestoredTurn)> = groups
        .into_iter()
        .filter(|(_, units, g)| *units > 0 || !g.tools.is_empty() || !g.fails.is_empty())
        .map(|(t, _, g)| (t, g))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Fold raw JSONL lines into per-turn groups. Pure and corrupt-tolerant; sorted by turn.
pub fn fold_steps<S: AsRef<str>>(lines: &[S]) -> Vec<RestoredTurn> {
    fold_inner(lines.iter().map(AsRef::as_ref))
        .into_iter()
        .map(|(_, g)| g)
        .collect()
}

// ── recorder state (per process) ──

struct PendingThink {
    turn: f64,
    text: String,
    units: usize, // JS length of text
    over: bool,
}

#[derive(Default)]
struct State {
    turn_ordinals: HashMap<String, f64>,
    pending_think: HashMap<String, PendingThink>,
    written_steps: HashMap<(String, u64), usize>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<State>> {
    STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = state();
    f(g.get_or_insert_with(State::default))
}

/// `sid.replace(/[^A-Za-z0-9._-]/g, "_").slice(0, 120)` (per UTF-16 unit).
fn sanitize_sid(sid: &str) -> String {
    let mut safe = String::with_capacity(sid.len());
    for c in sid.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            safe.push(c);
        } else {
            for _ in 0..c.len_utf16() {
                safe.push('_');
            }
        }
    }
    safe.truncate(120);
    safe
}

fn steps_dir() -> Option<PathBuf> {
    match std::env::var("LUCID_STEPS_DIR") {
        Ok(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => Some(home_dir()?.join(".omp").join("lucid-steps")),
    }
}

fn steps_file(sid: Option<&str>) -> Option<PathBuf> {
    let sid = sid?;
    if js_trim(sid).is_empty() {
        return None;
    }
    let safe = sanitize_sid(sid);
    if !safe.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(steps_dir()?.join(format!("{safe}.jsonl")))
}

fn append(file: &Path, mut line: String) {
    if let Some(dir) = file.parent()
        && fs::create_dir_all(dir).is_err()
    {
        return;
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(file) {
        line.push('\n');
        let _ = f.write_all(line.as_bytes());
    }
}

fn read_lossy(file: &Path) -> Option<String> {
    fs::read(file)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// UTC ISO-8601 with milliseconds for a Unix epoch time in ms (`Date.prototype.toISOString`).
fn iso_from_ms(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // civil_from_days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

pub(crate) fn now_iso() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        // Saturate: ms since epoch never exceeds i64 in practice.
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    iso_from_ms(ms)
}

/// Current ordinal, lazily seeded from the sidecar's own max turn on first touch.
fn current_turn(st: &mut State, sid: &str) -> f64 {
    if let Some(&t) = st.turn_ordinals.get(sid) {
        return t;
    }
    let mut max = 0.0f64;
    if let Some(file) = steps_file(Some(sid)) {
        let raw = read_lossy(&file).unwrap_or_default();
        for (t, _) in fold_inner(raw.split('\n')) {
            max = max.max(t);
        }
    }
    st.turn_ordinals.insert(sid.to_string(), max);
    max
}

fn flush_think(st: &mut State, sid: &str) {
    let Some(buf) = st.pending_think.remove(sid) else {
        return;
    };
    if buf.units == 0 {
        return;
    }
    if let Some(file) = steps_file(Some(sid)) {
        append(
            &file,
            format!(
                "{{\"k\":\"think\",\"turn\":{},\"text\":{},\"over\":{},\"at\":{}}}",
                json_num(buf.turn),
                json_str(&buf.text),
                buf.over,
                json_str(&now_iso())
            ),
        );
    }
}

/// A user prompt is starting: flush the previous turn's thinking and advance the ordinal.
pub fn begin_step_turn(sid: Option<&str>) {
    let Some(file) = steps_file(sid) else { return };
    let Some(sid) = sid else { return };
    with_state(|st| {
        flush_think(st, sid);
        let turn = current_turn(st, sid) + 1.0;
        st.turn_ordinals.insert(sid.to_string(), turn);
        append(
            &file,
            format!(
                "{{\"k\":\"prompt\",\"turn\":{},\"at\":{}}}",
                json_num(turn),
                json_str(&now_iso())
            ),
        );
    });
}

/// The turn settled: persist the buffered thinking.
pub fn end_step_turn(sid: Option<&str>) {
    if let Some(sid) = sid.filter(|s| !s.is_empty()) {
        with_state(|st| flush_think(st, sid));
    }
}

/// Re-anchor the ordinal to the transcript's real user-message count. Only ever raises.
pub fn sync_step_turns(sid: Option<&str>, user_count: f64) {
    let Some(sid) = sid.filter(|s| !s.is_empty()) else {
        return;
    };
    if steps_file(Some(sid)).is_none() {
        return;
    }
    let u = if user_count.is_nan() { 0.0 } else { user_count };
    let n = u.floor().max(0.0);
    with_state(|st| {
        if n > current_turn(st, sid) {
            st.turn_ordinals.insert(sid.to_string(), n);
        }
    });
}

/// Observe one `ChatEvent`. Anything but thinking/tool/block returns immediately.
pub fn note_step_event(sid: Option<&str>, e: &StepEventLike) {
    let ty = e.event_type.as_str();
    if ty != "thinking" && ty != "tool" && ty != "block" {
        return;
    }
    let Some(sid) = sid.filter(|s| !s.is_empty()) else {
        return;
    };
    let Some(file) = steps_file(Some(sid)) else {
        return;
    };
    with_state(|st| {
        let turn = current_turn(st, sid);
        if turn < 1.0 {
            return;
        }
        if ty == "thinking" {
            #[expect(clippy::float_cmp, reason = "exact JS `!==` on integer turn ordinals")]
            let other_turn = st.pending_think.get(sid).is_some_and(|b| b.turn != turn);
            if other_turn {
                flush_think(st, sid);
            }
            let buf = st
                .pending_think
                .entry(sid.to_string())
                .or_insert_with(|| PendingThink {
                    turn,
                    text: String::new(),
                    units: 0,
                    over: false,
                });
            let room = THINK_CAP.saturating_sub(buf.units);
            if room == 0 {
                buf.over = true;
                return;
            }
            let t = e.text.as_deref().unwrap_or("");
            let tl = len_utf16(t);
            if tl > room {
                buf.text.push_str(slice_utf16(t, room));
                buf.units += room;
                buf.over = true;
            } else {
                buf.text.push_str(t);
                buf.units += tl;
            }
            return;
        }
        let key = (sid.to_string(), turn.to_bits());
        let n = st.written_steps.get(&key).copied().unwrap_or(0);
        if n >= STEP_CAP {
            return;
        }
        if ty == "tool" {
            st.written_steps.insert(key, n + 1);
            append(
                &file,
                format!(
                    "{{\"k\":\"tool\",\"turn\":{},\"name\":{},\"detail\":{},\"at\":{}}}",
                    json_num(turn),
                    json_str(&cap(e.name.as_deref(), FIELD_CAP)),
                    json_str(&cap(e.detail.as_deref(), FIELD_CAP)),
                    json_str(&now_iso())
                ),
            );
        } else if e.quarantined == Some(false) {
            st.written_steps.insert(key, n + 1);
            let mut line = format!(
                "{{\"k\":\"fail\",\"turn\":{},\"tool\":{},\"reason\":{}",
                json_num(turn),
                json_str(&cap(e.tool.as_deref(), FIELD_CAP)),
                json_str(&cap(e.reason.as_deref(), FIELD_CAP))
            );
            if let Some(c) = e.command.as_deref().filter(|c| !c.is_empty()) {
                let _ = write!(line, ",\"command\":{}", json_str(&cap(Some(c), FIELD_CAP)));
            }
            if let Some(d) = e.detail.as_deref().filter(|d| !d.is_empty()) {
                let _ = write!(line, ",\"detail\":{}", json_str(&cap(Some(d), DETAIL_CAP)));
            }
            let _ = write!(line, ",\"at\":{}}}", json_str(&now_iso()));
            append(&file, line);
        }
    });
}

/// The restored per-turn activity for a session.
pub fn read_turn_steps(sid: Option<&str>) -> Vec<RestoredTurn> {
    let Some(file) = steps_file(sid) else {
        return vec![];
    };
    let Some(sid) = sid else { return vec![] };
    with_state(|st| flush_think(st, sid));
    match read_lossy(&file) {
        Some(raw) => fold_inner(raw.split('\n'))
            .into_iter()
            .map(|(_, g)| g)
            .collect(),
        None => vec![],
    }
}

/// Remove a session's sidecar.
pub fn delete_steps(sid: Option<&str>) {
    let Some(file) = steps_file(sid) else { return };
    let Some(sid) = sid else { return };
    let _ = fs::remove_file(&file);
    with_state(|st| {
        st.turn_ordinals.remove(sid);
        st.pending_think.remove(sid);
    });
}

/// Drop all in-memory state.
pub fn reset_steps_for_test() {
    *state() = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_match_js() {
        assert_eq!(iso_from_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_from_ms(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(iso_from_ms(1_798_243_199_999), "2026-12-25T23:59:59.999Z");
        assert_eq!(sanitize_sid("a/b\u{1F600}.c"), "a_b__.c");
        assert_eq!(sanitize_sid(&"x".repeat(130)).len(), 120);
        assert!(
            steps_file(Some("..")).is_none()
                && steps_file(Some("/")).is_none()
                && steps_file(Some(" ")).is_none()
        );
        assert_eq!(js_num(1e21), "1e+21");
        assert_eq!(js_num(1.0), "1");
        assert_eq!(json_num(f64::INFINITY), "null");
    }

    #[test]
    fn fold_basics() {
        let lines = [
            r#"{"k":"tool","turn":2,"name":"","detail":5}"#,
            "garbage",
            r#"{"k":"think","turn":"1","text":"hi","over":true}"#,
            r#"{"k":"prompt","turn":3}"#,
            r#"{"k":"fail","turn":2,"tool":"bash","reason":"r","command":"","detail":"d"}"#,
        ];
        let out = fold_steps(&lines);
        assert_eq!(out.len(), 2);
        assert_eq!(
            (
                out[0].turn,
                out[0].thinking.as_str(),
                out[0].thinking_truncated
            ),
            (1, "hi", true)
        );
        assert_eq!(
            out[1].tools[0],
            StepTool {
                name: "tool".into(),
                detail: "5".into()
            }
        );
        assert_eq!(out[1].fails[0].command, None);
        assert_eq!(out[1].fails[0].detail.as_deref(), Some("d"));
    }
}
