// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! When a fleet lane starts needing the user (port of `desktop/attention.ts`, P-ATTN.1, ADR-0781).
//! Pure: [`attention_transitions`] reads two looks at the fleet and says which lanes to tell about.
//!
//! - entering needs-approval notifies "needs-approval";
//! - becoming likely stuck notifies "stuck" (a lane that recovers and stalls again counts again);
//! - entering awaiting-input notifies "needs-input" (a lane that came up, or came back), but not
//!   one that never finished a turn: nobody prompted it, so it waits on nobody;
//! - a running turn that settles as done notifies "done", also when a whole turn ran between two looks;
//! - a failed or canceled turn raises no OS notification: `notify` is false, an unread mark only;
//! - an answered approval going back to awaiting-input, and a user's Stop, raise nothing;
//! - a lane that stays in a state never repeats.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use lucid_relay_client::fleet_status::{
    DisplayLane, StuckLane, display_status, lane_is_attention, newly_stuck,
};
use serde::Serialize;
use serde_json::Value;

/// The renderer preference the notification settings are stored under.
pub const ATTENTION_PREFS_KEY: &str = "lucid.attention.v1";

/// Why a lane needs the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[expect(
    clippy::exhaustive_enums,
    reason = "the TS union is closed and callers match it"
)]
pub enum AttentionKind {
    /// Waiting for the next prompt.
    NeedsInput,
    /// Waiting for an approval.
    NeedsApproval,
    /// Likely stuck.
    Stuck,
    /// Finished its turn.
    Done,
    /// Stopped with an error (never an OS notification).
    Failed,
}

/// The kinds the user can switch OS notifications for.
pub const NOTIFY_KINDS: [AttentionKind; 4] = [
    AttentionKind::NeedsApproval,
    AttentionKind::NeedsInput,
    AttentionKind::Stuck,
    AttentionKind::Done,
];

impl AttentionKind {
    /// Parse the wire name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "needs-input" => Self::NeedsInput,
            "needs-approval" => Self::NeedsApproval,
            "stuck" => Self::Stuck,
            "done" => Self::Done,
            "failed" => Self::Failed,
            _ => return None,
        })
    }

    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NeedsInput => "needs-input",
            Self::NeedsApproval => "needs-approval",
            Self::Stuck => "stuck",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// `ATTENTION_KIND_LABEL`: the wording the bell shows.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsApproval => "Needs approval",
            Self::NeedsInput => "Waiting on you",
            Self::Stuck => "Likely stuck",
            Self::Done => "Finished",
            Self::Failed => "Failed",
        }
    }
}

/// One lane entering a state the user should hear about.
#[derive(Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS event shape")]
pub struct AttentionEvent {
    /// The lane.
    pub lane_id: String,
    /// Its display name.
    pub lane_name: String,
    /// Why.
    pub kind: AttentionKind,
    /// Epoch ms of the look that saw the entry.
    #[serde(serialize_with = "crate::js::number")]
    pub at: f64,
    /// `false`: an unread mark only, never an OS notification.
    pub notify: bool,
}

/// The name is left out: policy may hide agent names (ADR-0804).
impl fmt::Debug for AttentionEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttentionEvent")
            .field("lane_id", &self.lane_id)
            .field("kind", &self.kind)
            .field("at", &self.at)
            .field("notify", &self.notify)
            .finish_non_exhaustive()
    }
}

/// What a look at one lane needs.
#[derive(Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS input shape")]
pub struct AttentionLane {
    /// Stable lane id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Engine status.
    pub status: String,
    /// Finished turns.
    pub turns: u64,
    /// When the lane was created, epoch ms.
    pub created_at: Option<f64>,
    /// `progress.liveness.state`.
    pub liveness_state: Option<String>,
    /// The host's stuck verdict, as a phone guest receives it.
    pub stuck: bool,
}

impl fmt::Debug for AttentionLane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttentionLane")
            .field("id", &self.id)
            .field("status", &self.status)
            .field("turns", &self.turns)
            .field("stuck", &self.stuck)
            .finish_non_exhaustive()
    }
}

/// A lane at the previous look.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SeenLane {
    /// The status a surface showed (`likely-stuck` included).
    pub status: String,
    /// Finished turns.
    pub turns: u64,
}

/// What the previous look saw. The default is TS `EMPTY_ATTENTION`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AttentionSnapshot {
    /// Every lane of that look.
    pub lanes: BTreeMap<String, SeenLane>,
    /// The likely stuck ones.
    pub stuck: HashSet<String>,
}

/// The result of [`attention_transitions`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AttentionTransitions {
    /// What to tell the user about, in lane order.
    pub events: Vec<AttentionEvent>,
    /// The snapshot to keep for the next look.
    pub next: AttentionSnapshot,
}

/// The events between two looks at the fleet. A lane missing from `prev` is read as coming from
/// `starting`, except one created before `baseline_before` (a lane an engine restart reattached): that
/// one is only recorded.
#[must_use]
pub fn attention_transitions(
    prev: &AttentionSnapshot,
    lanes: &[AttentionLane],
    at: f64,
    baseline_before: Option<f64>,
) -> AttentionTransitions {
    // `newly_stuck` reads only the liveness verdict, so a guest's `stuck` flag is folded into it.
    let stalls: Vec<StuckLane> = lanes
        .iter()
        .map(|l| StuckLane {
            id: l.id.clone(),
            status: l.status.clone(),
            liveness_state: if l.stuck {
                Some("stuck".into())
            } else {
                l.liveness_state.clone()
            },
        })
        .collect();
    let stuck = newly_stuck(&prev.stuck, &stalls);
    let fresh: HashSet<&str> = stuck.fresh.iter().map(|l| l.id.as_str()).collect();
    let mut seen = BTreeMap::new();
    let mut events = Vec::new();
    for lane in lanes {
        let status = display_status(&DisplayLane {
            status: lane.status.clone(),
            stuck: lane.stuck,
            liveness_state: lane.liveness_state.clone(),
        });
        seen.insert(
            lane.id.clone(),
            SeenLane {
                status: status.clone(),
                turns: lane.turns,
            },
        );
        let before = prev.lanes.get(&lane.id);
        if before.is_none() && baseline_before.is_some_and(|b| lane.created_at.unwrap_or(at) < b) {
            continue;
        }
        let was = before.map_or("starting", |b| b.status.as_str());
        let kind = if fresh.contains(lane.id.as_str()) {
            Some(AttentionKind::Stuck)
        } else {
            entry_kind(was, &status, before.map_or(0, |b| b.turns), lane.turns)
        };
        let Some(kind) = kind else { continue };
        // A lane comes up from these; from any other state awaiting-input means a canceled turn.
        let came_up = matches!(was, "starting" | "error" | "stopped");
        if kind == AttentionKind::NeedsInput && came_up && lane.turns == 0 {
            continue;
        }
        let notify = match kind {
            AttentionKind::Failed => false,
            AttentionKind::NeedsInput => came_up,
            _ => true,
        };
        events.push(AttentionEvent {
            lane_id: lane.id.clone(),
            lane_name: lane.name.clone(),
            kind,
            at,
            notify,
        });
    }
    AttentionTransitions {
        events,
        next: AttentionSnapshot {
            lanes: seen,
            stuck: stuck.now.into_iter().collect(),
        },
    }
}

/// The kind a change of status raises; likely stuck is `newly_stuck`'s, once per stall.
fn entry_kind(was: &str, now: &str, turns_before: u64, turns: u64) -> Option<AttentionKind> {
    if now == was {
        return (now == "done" && turns > turns_before).then_some(AttentionKind::Done);
    }
    if lane_is_attention(now) {
        return match now {
            // The user just answered.
            "awaiting-input" if was == "needs-approval" => None,
            "awaiting-input" => Some(AttentionKind::NeedsInput),
            "needs-approval" => Some(AttentionKind::NeedsApproval),
            _ => None,
        };
    }
    match now {
        "done" => Some(AttentionKind::Done),
        "error" => Some(AttentionKind::Failed),
        _ => None,
    }
}

/// The user's notification settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS settings shape")]
pub struct AttentionPrefs {
    /// OS notifications at all. The bell lists open items either way.
    pub enabled: bool,
    /// The OS notification sound.
    pub sound: bool,
    /// Per kind switch, indexed like [`NOTIFY_KINDS`].
    pub kinds: [bool; 4],
}

impl Default for AttentionPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: false,
            kinds: [true; 4],
        }
    }
}

/// `parseAttentionPrefs`: the stored JSON (a string) or the object, read leniently; any missing or
/// malformed field keeps its default.
#[must_use]
pub fn parse_attention_prefs(raw: &Value) -> AttentionPrefs {
    let parsed;
    let o = if let Value::String(s) = raw {
        parsed = lucid_base::json::parse(s).unwrap_or(Value::Null);
        &parsed
    } else {
        raw
    };
    let mut prefs = AttentionPrefs::default();
    let Value::Object(rec) = o else { return prefs };
    let read = |v: Option<&Value>, to: &mut bool| {
        if let Some(b) = v.and_then(Value::as_bool) {
            *to = b;
        }
    };
    read(rec.get("enabled"), &mut prefs.enabled);
    read(rec.get("sound"), &mut prefs.sound);
    let kinds = rec.get("kinds").and_then(Value::as_object);
    for (to, kind) in prefs.kinds.iter_mut().zip(NOTIFY_KINDS) {
        read(kinds.and_then(|k| k.get(kind.as_str())), to);
    }
    prefs
}

/// `serializeAttentionPrefs`: the bytes `JSON.stringify` writes.
#[must_use]
pub fn serialize_attention_prefs(p: &AttentionPrefs) -> String {
    let [approval, input, stuck, done] = p.kinds;
    format!(
        r#"{{"enabled":{},"sound":{},"kinds":{{"needs-approval":{approval},"needs-input":{input},"stuck":{stuck},"done":{done}}}}}"#,
        p.enabled, p.sound
    )
}

/// What the user is looking at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct UserView<'a> {
    /// The main window has focus.
    pub focused: bool,
    /// The lane the window shows.
    pub viewing_lane_id: Option<&'a str>,
}

/// `wantsOsNotification`: the event allows it, the settings allow it, and it is not about the lane the
/// user is looking at in a focused window.
#[must_use]
pub fn wants_os_notification(
    ev: &AttentionEvent,
    prefs: &AttentionPrefs,
    view: UserView<'_>,
) -> bool {
    let switched_on = NOTIFY_KINDS
        .iter()
        .zip(prefs.kinds)
        .any(|(k, on)| *k == ev.kind && on);
    if !ev.notify || !prefs.enabled || !switched_on {
        return false;
    }
    !(view.focused && view.viewing_lane_id == Some(ev.lane_id.as_str()))
}

/// `attentionText`: the OS notification's title and body.
#[must_use]
pub fn attention_text(ev: &AttentionEvent) -> (String, &'static str) {
    // "An agent": the engine hid the name, so the title names no one.
    let who = if ev.lane_name == "An agent" {
        "An agent".to_owned()
    } else {
        format!("Agent \"{}\"", ev.lane_name)
    };
    let (does, body) = match ev.kind {
        AttentionKind::NeedsApproval => (
            "needs your approval",
            "Open it to allow or deny the request.",
        ),
        AttentionKind::NeedsInput => ("is waiting on you", "Open it to send the next prompt."),
        AttentionKind::Stuck => (
            "is likely stuck",
            "A running tool call shows no activity. Open it to stop the turn or restart the agent.",
        ),
        AttentionKind::Done => ("finished its turn", "Open it to review the result."),
        AttentionKind::Failed => ("stopped with an error", "Open it to see what went wrong."),
    };
    (format!("{who} {does}"), body)
}

/// `attentionAge`: "now", "5m", "2h", "3d".
#[must_use]
pub fn attention_age(at: f64, now: f64) -> String {
    let s = ((now - at) / 1000.0).round().max(0.0);
    if s < 45.0 {
        return "now".into();
    }
    let m = (s / 60.0).round();
    if m < 60.0 {
        return format!("{}m", lucid_session::util::js_num(m));
    }
    let h = (m / 60.0).round();
    if h < 24.0 {
        format!("{}h", lucid_session::util::js_num(h))
    } else {
        format!("{}d", lucid_session::util::js_num((h / 24.0).round()))
    }
}
