// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/turn_pending.ts` (P-STALL.2, ADR-0263): which tool calls / spawned subagent tasks a
//! turn is still waiting on. Pure: the caller owns the `OpenCalls` map and feeds it raw ACP
//! session/update payloads.
use crate::util::{js_string, js_trim, len_utf16, slice_utf16};
use serde_json::{Map, Value};

/// An open (not yet settled) tool call in the current turn.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingCall {
    /// Short human label.
    pub label: String,
    /// Start time, epoch ms.
    pub started_at: f64,
}

/// The user-facing view of one pending call, carried on the `{ type:"slow" }` `ChatEvent`.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingView {
    /// Short human label.
    pub label: String,
    /// Milliseconds since the call started.
    pub elapsed_ms: f64,
}

/// One subtask of an omp `task` call.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskCallItem {
    /// Agent kind (defaults to "task").
    pub agent: String,
    /// Optional subtask name.
    pub name: String,
    /// The subtask prompt.
    pub task: String,
}

/// Insertion-ordered map of open calls (JS `Map` semantics: re-inserting a key keeps its position).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenCalls {
    entries: Vec<(String, PendingCall)>,
}

impl OpenCalls {
    /// Number of open calls.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether no call is open.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// Whether `id` is open.
    pub fn contains(&self, id: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == id)
    }
    /// The open call with `id`.
    pub fn get(&self, id: &str) -> Option<&PendingCall> {
        self.entries.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }
    /// Insert or replace (keeping position).
    pub fn insert(&mut self, id: String, call: PendingCall) {
        match self.entries.iter_mut().find(|(k, _)| *k == id) {
            Some(slot) => slot.1 = call,
            None => self.entries.push((id, call)),
        }
    }
    /// Remove and return the call with `id`.
    pub fn remove(&mut self, id: &str) -> Option<PendingCall> {
        let i = self.entries.iter().position(|(k, _)| k == id)?;
        Some(self.entries.remove(i).1)
    }
    /// Open calls in insertion order.
    pub fn values(&self) -> impl Iterator<Item = &PendingCall> {
        self.entries.iter().map(|(_, v)| v)
    }
}

/// Terminal `tool_call_update` statuses; anything else (`pending`/`in_progress`) keeps the call open.
const TERMINAL: [&str; 5] = ["completed", "failed", "rejected", "cancelled", "canceled"];

const LABEL_CAP: usize = 80;

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn item(t: &Map<String, Value>) -> TaskCallItem {
    let s = |k: &str| t.get(k).and_then(Value::as_str);
    TaskCallItem {
        agent: s("agent")
            .map(js_trim)
            .filter(|a| !a.is_empty())
            .unwrap_or("task")
            .to_string(),
        name: s("name").map_or("", js_trim).to_string(),
        task: s("task").unwrap_or("").to_string(),
    }
}

/// omp's `task` tool input, or None for any other tool (`Value::Null` == undefined).
pub fn parse_task_call(raw_input: &Value) -> Option<Vec<TaskCallItem>> {
    let ri = raw_input.as_object()?;
    if let Some(Value::Array(tasks)) = ri.get("tasks") {
        let items: Vec<TaskCallItem> = tasks
            .iter()
            .filter_map(Value::as_object)
            .filter(|t| t.get("task").is_some_and(Value::is_string))
            .map(item)
            .collect();
        return if items.is_empty() { None } else { Some(items) };
    }
    if ri.get("task").is_some_and(Value::is_string)
        && (ri.get("agent").is_some_and(Value::is_string) || !ri.contains_key("op"))
    {
        return Some(vec![item(ri)]);
    }
    None
}

/// A short, human label for a `tool_call` update (`u`: {title, kind, rawInput}).
pub fn pending_label(u: &Value) -> String {
    let title = str_field(u, "title").map_or("", js_trim);
    let label = if let Some(task) = parse_task_call(u.get("rawInput").unwrap_or(&Value::Null)) {
        let mut agents: Vec<&str> = Vec::new();
        for t in &task {
            if !agents.contains(&t.agent.as_str()) {
                agents.push(&t.agent);
            }
        }
        let count = if task.len() > 1 {
            format!(" \u{d7}{}", task.len())
        } else {
            String::new()
        };
        let suffix = if title.is_empty() {
            String::new()
        } else {
            format!(": {title}")
        };
        format!("subagent {}{count}{suffix}", agents.join("+"))
    } else {
        let kind = str_field(u, "kind")
            .filter(|k| !k.is_empty())
            .unwrap_or("tool");
        if !title.is_empty() && title.to_lowercase() != kind.to_lowercase() {
            format!("{kind}: {title}")
        } else {
            kind.to_string()
        }
    };
    if len_utf16(&label) > LABEL_CAP {
        format!("{}\u{2026}", slice_utf16(&label, LABEL_CAP - 1))
    } else {
        label
    }
}

/// `u.toolCallId == null ? "" : String(u.toolCallId)`.
fn call_id(u: &Value) -> String {
    match u.get("toolCallId") {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_string(v),
    }
}

/// `TERMINAL.has(String(u.status ?? ""))`.
fn is_terminal(u: &Value) -> bool {
    let status = match u.get("status") {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_string(v),
    };
    TERMINAL.contains(&status.as_str())
}

/// Record a new `tool_call` as open. No id, or a call that arrives already terminal, is not tracked.
pub fn track_tool_call(open: &mut OpenCalls, u: &Value, now: f64) {
    let id = call_id(u);
    if id.is_empty() || is_terminal(u) {
        return;
    }
    open.insert(
        id,
        PendingCall {
            label: pending_label(u),
            started_at: now,
        },
    );
}

/// Settle a `tool_call_update`: a terminal status closes the call; progress updates keep it open.
pub fn settle_tool_call(open: &mut OpenCalls, u: &Value) {
    let id = call_id(u);
    if !id.is_empty() && is_terminal(u) {
        open.remove(&id);
    }
}

/// The pending set for a slow notice: longest-running first (stable), capped.
pub fn pending_snapshot(open: &OpenCalls, now: f64, cap: usize) -> Vec<PendingView> {
    let mut views: Vec<PendingView> = open
        .values()
        .map(|c| {
            // Math.max(0, d): NaN propagates, -0 becomes +0.
            let d = now - c.started_at;
            let elapsed_ms = if d.is_nan() || d > 0.0 { d } else { 0.0 };
            PendingView {
                label: c.label.clone(),
                elapsed_ms,
            }
        })
        .collect();
    // Stable insertion sort on the JS comparator `b - a` (a NaN result keeps the order). Not
    // `sort_by`: a NaN comparator is not a total order and std may panic on it.
    for i in 1..views.len() {
        let mut j = i;
        while j > 0 && views[j].elapsed_ms - views[j - 1].elapsed_ms > 0.0 {
            views.swap(j - 1, j);
            j -= 1;
        }
    }
    views.truncate(cap);
    views
}
