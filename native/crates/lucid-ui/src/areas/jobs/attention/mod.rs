// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Needs you" inbox in the UI (`desktop/renderer/attention_bell.ts`, P-ATTN.1, ADR-0781): the
//! title-bar bell with its dropdown ([`AttentionBell`]) and the Settings > Notifications card
//! ([`NotificationsCard`]). This file holds the pure half: the wire shapes, the wording taken from
//! `desktop/attention.ts`, and the notification preferences. The engine keeps the inbox and decides
//! what is open; the UI only shows it and acknowledges items.

mod bell;
mod dropdown;
mod glyph;
mod settings;

#[cfg(test)]
mod tests;

pub use bell::AttentionBell;
pub use settings::{Host, NotificationsCard, SUB, TITLE};

use serde_json::Value as Json;

/// How often the bell asks the engine, in seconds (`POLL_MS`), besides every window focus.
pub const POLL_SECS: f64 = 3.0;

/// A list read unanswered this long counts as failed, in seconds. `ApiEngine` sets no request
/// timeout, and without this one hung read would stop the polling.
pub const LIST_DEADLINE_SECS: f64 = 10.0;

/// The engine-kept renderer preference holding the notification switches (`ATTENTION_PREFS_KEY`).
pub const PREFS_KEY: &str = "lucid.attention.v1";

/// The bell's tooltip (`#tbAttn` `data-tip`, `Title|Description`).
pub const BELL_TIP: &str = "Needs you|Agents waiting on you, asking for approval, likely stuck, or finished. Choose one to open it.";

/// The dropdown's text when nothing is open.
pub const EMPTY_TEXT: &str = "Nothing needs you right now.";

/// What an open item is about (`AttentionKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// The agent asks for a permission decision.
    NeedsApproval,
    /// The agent came up and waits for its next prompt.
    NeedsInput,
    /// A running tool call shows no activity.
    Stuck,
    /// The agent finished its turn.
    Done,
    /// The turn ended in an error.
    Failed,
}

/// The kinds the Settings card has a switch for, in the TS order (`NOTIFY_KINDS`).
pub const NOTIFY_KINDS: [Kind; 4] = [
    Kind::NeedsApproval,
    Kind::NeedsInput,
    Kind::Stuck,
    Kind::Done,
];

impl Kind {
    /// Reads the wire name (`needs-approval`, `needs-input`, `stuck`, `done`, `failed`).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "needs-approval" => Self::NeedsApproval,
            "needs-input" => Self::NeedsInput,
            "stuck" => Self::Stuck,
            "done" => Self::Done,
            "failed" => Self::Failed,
            _ => return None,
        })
    }

    /// The wire name.
    pub fn wire(self) -> &'static str {
        match self {
            Self::NeedsApproval => "needs-approval",
            Self::NeedsInput => "needs-input",
            Self::Stuck => "stuck",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// The label shown in the bell and the Settings card (`ATTENTION_KIND_LABEL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsApproval => "Needs approval",
            Self::NeedsInput => "Waiting on you",
            Self::Stuck => "Likely stuck",
            Self::Done => "Finished",
            Self::Failed => "Failed",
        }
    }

    /// The kit icon name the TS draws (`KIND_ICON`).
    pub fn icon(self) -> &'static str {
        match self {
            Self::NeedsApproval => "shield",
            Self::NeedsInput => "chat",
            Self::Stuck => "clock",
            Self::Done => "check",
            Self::Failed => "close",
        }
    }

    /// The palette token tinting the icon (`.attn-row[data-kind] .tick`).
    pub fn tone(self) -> &'static str {
        match self {
            Self::NeedsApproval => "amber",
            Self::NeedsInput => "cyan",
            Self::Stuck | Self::Failed => "red",
            Self::Done => "green",
        }
    }

    /// The Settings switch's note after its label (`KIND_NOTE`); `None` for [`Kind::Failed`].
    pub fn note(self) -> Option<&'static str> {
        Some(match self {
            Self::NeedsApproval => "an agent asks to run something only you can allow.",
            Self::NeedsInput => "an agent came up and is ready for its next prompt.",
            Self::Stuck => "a running tool call shows no activity.",
            Self::Done => "an agent finished its turn.",
            Self::Failed => return None,
        })
    }
}

/// One open item (`BellItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The engine's sequence number.
    pub seq: f64,
    /// The agent's lane.
    pub lane_id: String,
    /// The agent's name, unmasked (`?names=app`).
    pub lane_name: String,
    /// What it needs.
    pub kind: Kind,
    /// When it was raised, ms since the epoch.
    pub at: f64,
}

/// What a readable `/api/attention` reply holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// The open items, newest first as sent.
    pub items: Vec<Item>,
    /// Some rows were malformed and are not in `items`.
    pub partial: bool,
}

/// The open items in a `/api/attention` reply body (`{ ok: true, data: { items } }`); malformed
/// rows are dropped (`itemsOf`). `None` when the reply is not a list: refused, no item list, or
/// rows of which none can be read, so that it never passes for an empty inbox.
pub fn items_of(body: &str) -> Option<Listed> {
    let reply = lucid_base::json::parse(body).ok()?;
    if reply.get("ok")?.as_bool() != Some(true) {
        return None;
    }
    let list = reply.get("data")?.get("items")?.as_array()?;
    let items: Vec<Item> = list
        .iter()
        .filter_map(|i| {
            Some(Item {
                seq: i.get("seq")?.as_f64()?,
                lane_id: i.get("lane_id")?.as_str()?.to_owned(),
                lane_name: i.get("lane_name")?.as_str()?.to_owned(),
                kind: Kind::parse(i.get("kind")?.as_str()?)?,
                // Clamped so time arithmetic stays sane on a hostile or corrupt store.
                at: i.get("at")?.as_f64()?.clamp(-1e15, 1e15),
            })
        })
        .collect();
    if items.is_empty() && !list.is_empty() {
        return None;
    }
    Some(Listed {
        partial: items.len() < list.len(),
        items,
    })
}

/// JS `Math.round`: halves round up.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// "now", "5m", "2h", "3d": how long ago an item was raised (`attentionAge`).
pub fn age(at: f64, now: f64) -> String {
    let s = js_round((now - at) / 1000.0).max(0.0);
    if s < 45.0 {
        return "now".into();
    }
    let m = js_round(s / 60.0);
    if m < 60.0 {
        return format!("{m}m");
    }
    let h = js_round(m / 60.0);
    if h < 24.0 {
        format!("{h}h")
    } else {
        format!("{}d", js_round(h / 24.0))
    }
}

/// The badge text: the count, capped at `99+`.
pub fn count_text(n: usize) -> String {
    if n > 99 { "99+".into() } else { n.to_string() }
}

/// The bell's accessible name.
pub fn bell_label(n: usize) -> String {
    if n == 0 {
        "Needs you: nothing open".into()
    } else {
        format!("Needs you: {n} open")
    }
}

/// The dropdown header's right side: `N open` or `all clear`.
pub fn head_text(n: usize) -> String {
    if n == 0 {
        "all clear".into()
    } else {
        format!("{n} open")
    }
}

/// An item row's second text: `<kind label> · <age>`.
pub fn row_meta(item: &Item, now: f64) -> String {
    format!("{} \u{b7} {}", item.kind.label(), age(item.at, now))
}

/// An item row's tooltip (`data-tip`).
pub fn row_tip(item: &Item) -> String {
    format!("{}|{}. Open the agent.", item.lane_name, item.kind.label())
}

/// The notification switches (`AttentionPrefs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// OS notifications at all. The bell lists open items either way.
    pub enabled: bool,
    /// The OS notification sound.
    pub sound: bool,
    /// One switch per [`NOTIFY_KINDS`] entry, same order.
    pub kinds: [bool; 4],
}

impl Default for Prefs {
    /// `DEFAULT_ATTENTION_PREFS`: notifications on, sound off, every kind on.
    fn default() -> Self {
        Self {
            enabled: true,
            sound: false,
            kinds: [true; 4],
        }
    }
}

impl Prefs {
    /// Reads the stored value leniently (`parseAttentionPrefs`): a JSON string is parsed, then any
    /// missing or malformed field keeps its default.
    pub fn parse(raw: &Json) -> Self {
        let parsed;
        let o = match raw {
            Json::String(s) => {
                parsed = serde_json::from_str::<Json>(s).unwrap_or(Json::Null);
                &parsed
            }
            other => other,
        };
        let mut p = Self::default();
        let Some(rec) = o.as_object() else { return p };
        let flag = |v: Option<&Json>, d: bool| v.and_then(Json::as_bool).unwrap_or(d);
        p.enabled = flag(rec.get("enabled"), p.enabled);
        p.sound = flag(rec.get("sound"), p.sound);
        if let Some(k) = rec.get("kinds").and_then(Json::as_object) {
            for (slot, kind) in p.kinds.iter_mut().zip(NOTIFY_KINDS) {
                *slot = flag(k.get(kind.wire()), *slot);
            }
        }
        p
    }

    /// The stored JSON, keys in the TS order (`serializeAttentionPrefs`).
    pub fn serialize(&self) -> String {
        let kinds: Vec<String> = NOTIFY_KINDS
            .iter()
            .zip(self.kinds)
            .map(|(k, on)| format!("\"{}\":{on}", k.wire()))
            .collect();
        format!(
            "{{\"enabled\":{},\"sound\":{},\"kinds\":{{{}}}}}",
            self.enabled,
            self.sound,
            kinds.join(",")
        )
    }
}
