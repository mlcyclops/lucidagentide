// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The session list model: rows from `/api/sessions` (the engine's reply and the cached copy of
//! it), the model labels from `/api/config`, and the row texts (`desktop/renderer/app.ts`
//! `relTime`, `sessRow`, `modelLabel`).

use std::collections::HashMap;

use serde_json::Value;

use crate::areas::providers::picker::clean_model_name;
use crate::session_switch::{LiveBadge, SessionLive, live_badge};

/// What keeps a row's file from being opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Closed {
    /// It was read and holds no session.
    Damaged,
    /// It could not be read; it may be whole.
    Unreadable,
}

impl Closed {
    fn of(row: &Value) -> Option<Self> {
        let flag = |name| row.get(name).and_then(Value::as_bool) == Some(true);
        if flag("unreadable") {
            Some(Self::Unreadable)
        } else {
            flag("damaged").then_some(Self::Damaged)
        }
    }
}

/// One saved session as a row shows it.
#[derive(Debug)]
pub(super) struct SessionRow {
    pub(super) id: String,
    pub(super) title: String,
    model: String,
    /// `None` when the engine or the cache holds no readable time.
    updated_at: Option<f64>,
    turns: u64,
    live: Option<SessionLive>,
    spoke: Option<String>,
    pub(super) imported: bool,
    /// Why its file cannot be opened.
    pub(super) closed: Option<Closed>,
    /// Only search finds these; opening one restores it.
    pub(super) archived: bool,
    /// The matching conversation text of a search hit.
    pub(super) snippet: Option<String>,
}

impl SessionRow {
    fn parse(v: &Value) -> Option<Self> {
        let text = |key| v.get(key).and_then(Value::as_str);
        Some(Self {
            id: text("id")?.to_owned(),
            title: text("title").unwrap_or_default().to_owned(),
            model: text("model").unwrap_or("-").to_owned(),
            updated_at: v.get("updatedAt").and_then(Value::as_f64),
            // The cached copy is untyped data: anything but a count reads as 0.
            turns: v.get("turns").and_then(Value::as_u64).unwrap_or(0),
            live: v.get("live").and_then(parse_live),
            spoke: text("spoke").filter(|s| !s.is_empty()).map(str::to_owned),
            imported: v.get("imported").and_then(Value::as_bool) == Some(true),
            closed: Closed::of(v),
            archived: v.get("archived").and_then(Value::as_bool) == Some(true),
            snippet: text("snippet").filter(|s| !s.is_empty()).map(str::to_owned),
        })
    }

    /// Why the row cannot be opened (`whyClosed`).
    pub(super) fn why_closed(&self) -> Option<&'static str> {
        self.closed.map(|closed| match closed {
            Closed::Damaged => "Holds no readable chat, so there is nothing to open.",
            Closed::Unreadable => {
                "Can't be read right now. It is tried again the next time the list loads."
            }
        })
    }

    pub(super) fn badge(&self) -> Option<LiveBadge> {
        live_badge(self.live.as_ref())
    }

    /// The `agent "name"` line of a session a fleet agent ran and no longer holds.
    pub(super) fn agent_line(&self) -> Option<String> {
        match (self.badge(), &self.spoke) {
            (None, Some(name)) => Some(format!("agent \"{name}\"")),
            _ => None,
        }
    }

    /// The model id, when the engine sent one.
    pub(super) fn model_id(&self) -> Option<&str> {
        Some(self.model.as_str()).filter(|m| !m.is_empty() && *m != "-")
    }

    /// The bold model label.
    pub(super) fn model_label<'a>(&'a self, names: &'a HashMap<String, String>) -> &'a str {
        names.get(&self.model).map_or_else(
            || self.model.strip_prefix("anthropic/").unwrap_or(&self.model),
            String::as_str,
        )
    }

    /// `N turn(s) · time ago`, what follows the model label.
    pub(super) fn details(&self, now_ms: f64) -> String {
        let plural = if self.turns == 1 { "" } else { "s" };
        format!(
            "{} turn{plural} \u{b7} {}",
            self.turns,
            rel_time(now_ms, self.updated_at)
        )
    }
}

fn parse_live(v: &Value) -> Option<SessionLive> {
    let text = |key| v.get(key).and_then(Value::as_str).unwrap_or_default();
    match text("where") {
        "main" => Some(SessionLive::Main {
            busy: v.get("busy").and_then(Value::as_bool) == Some(true),
        }),
        "spoke" => Some(SessionLive::Spoke {
            lane_id: text("laneId").to_owned(),
            name: text("name").to_owned(),
            status: text("status").to_owned(),
        }),
        _ => None,
    }
}

/// `relTime`: "just now", "Nm ago", "Nh ago", "Nd ago", "unknown".
pub(crate) fn rel_time(now_ms: f64, then_ms: Option<f64>) -> String {
    let Some(then) = then_ms.filter(|t| t.is_finite()) else {
        return "unknown".to_owned();
    };
    let s = ((now_ms - then) / 1000.0).round();
    if s < 60.0 {
        return "just now".to_owned();
    }
    let m = (s / 60.0).floor();
    if m < 60.0 {
        return format!("{m}m ago");
    }
    let h = (m / 60.0).floor();
    if h < 24.0 {
        return format!("{h}h ago");
    }
    format!("{}d ago", (h / 24.0).floor())
}

/// The list as painted.
#[derive(Debug)]
pub(super) struct Listing {
    pub(super) rows: Vec<SessionRow>,
    /// The throwaway extraction sessions an import or AI learning left, grouped apart.
    pub(super) ingest: Vec<SessionRow>,
    /// How many chats are archived.
    pub(super) archived: u64,
    /// Sessions fleet agents ran that the engine left out.
    pub(super) hidden_spokes: u64,
}

impl Listing {
    /// The `data` of a list reply, which is also what the cache holds, or of a search reply. An engine older than
    /// P-KG-INGEST.1b sent the bare array of chats.
    pub(super) fn parse(data: &Value) -> Option<Self> {
        let rows = data
            .as_array()
            .or_else(|| data.get("sessions")?.as_array())
            .or_else(|| data.get("hits")?.as_array())?;
        let parse = |rows: &[Value]| rows.iter().filter_map(SessionRow::parse).collect();
        Some(Self {
            rows: parse(rows),
            ingest: data
                .get("ingest")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |rows| parse(rows)),
            archived: data.get("archived").and_then(Value::as_u64).unwrap_or(0),
            hidden_spokes: data
                .get("hiddenSpokes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }
}

/// The `data` of an `{ ok: true, data }` reply.
pub(super) fn reply_data(body: &str) -> Option<Value> {
    let mut v: Value = serde_json::from_str(body).ok()?;
    (v.get("ok").and_then(Value::as_bool) == Some(true))
        .then(|| v.get_mut("data").map(Value::take))?
}

/// Model id to display name, from the `model` option of `/api/config`.
pub(super) fn model_names(config: &Value) -> Option<HashMap<String, String>> {
    let text = |v: &Value, key| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let model = config
        .as_array()?
        .iter()
        .find(|c| c.get("id").and_then(Value::as_str) == Some("model"))?;
    Some(
        model
            .get("options")?
            .as_array()?
            .iter()
            .filter_map(|o| {
                let name = text(o, "name")?;
                Some((text(o, "value")?, clean_model_name(&name).to_owned()))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_time_matches_the_typescript() {
        let now = 1_000_000_000.0;
        let ago = |secs: f64| rel_time(now, Some(now - secs * 1000.0));
        assert_eq!(ago(-30.0), "just now");
        assert_eq!(ago(59.4), "just now");
        assert_eq!(ago(59.5), "1m ago");
        assert_eq!(ago(3599.0), "59m ago");
        assert_eq!(ago(3600.0), "1h ago");
        assert_eq!(ago(86_399.0), "23h ago");
        assert_eq!(ago(86_400.0), "1d ago");
        assert_eq!(rel_time(now, None), "unknown");
    }

    #[test]
    fn a_bad_row_field_does_not_drop_the_list() {
        let list = Listing::parse(&serde_json::json!({
            "sessions": [{"id": "a", "title": "t", "updatedAt": null, "turns": "<img>"}],
        }))
        .expect("list");
        assert_eq!(list.rows[0].details(0.0), "0 turns \u{b7} unknown");
    }
}
