// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! OS notifications for the "Needs you" inbox (P-ATTN.1, ADR-0781): the pure parts of `desktop/attention_notifier.ts`
//! and the slice of `desktop/attention.ts` it uses (`parseAttentionPrefs`, `wantsOsNotification`, `attentionText`).
//!
//! The shell polls the engine's `/api/attention` every [`ATTENTION_POLL_MS`] and hands each reply's `data` to
//! [`AttentionTracker::tick`]; the notices it returns go to a [`super::notifier::Notifier`]. A click restores and
//! focuses the window and sends [`ATTENTION_OPEN_CHANNEL`] with the lane id.

use serde_json::Value;

/// main -> renderer: open this lane.
pub const ATTENTION_OPEN_CHANNEL: &str = "lucid:attentionOpen";
/// How often the shell asks the engine, in ms.
pub const ATTENTION_POLL_MS: u64 = 2000;

/// Why a lane needs the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttentionKind {
    /// Waiting for an approval.
    NeedsApproval,
    /// Waiting for the next prompt.
    NeedsInput,
    /// Likely stuck.
    Stuck,
    /// Finished its turn.
    Done,
    /// Stopped with an error (never an OS notification).
    Failed,
}

impl AttentionKind {
    /// Parse the wire name.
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
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeedsApproval => "needs-approval",
            Self::NeedsInput => "needs-input",
            Self::Stuck => "stuck",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// Index into [`AttentionPrefs::kinds`]; `None` for `Failed`, which has no switch.
    fn switch(self) -> Option<usize> {
        NOTIFY_KINDS.iter().position(|k| *k == self)
    }
}

/// The kinds the user can switch, in `NOTIFY_KINDS` order.
pub const NOTIFY_KINDS: [AttentionKind; 4] = [
    AttentionKind::NeedsApproval,
    AttentionKind::NeedsInput,
    AttentionKind::Stuck,
    AttentionKind::Done,
];

/// The user's notification settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttentionPrefs {
    /// OS notifications at all.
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

impl AttentionPrefs {
    /// `parseAttentionPrefs`: the stored JSON (a string) or the object, read leniently; any missing or malformed field
    /// keeps its default.
    pub fn parse(raw: &Value) -> Self {
        let parsed;
        let o = if let Value::String(s) = raw {
            parsed = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
            &parsed
        } else {
            raw
        };
        let d = Self::default();
        let Value::Object(rec) = o else { return d };
        let bool_or = |v: Option<&Value>, dflt: bool| v.and_then(Value::as_bool).unwrap_or(dflt);
        let k = rec.get("kinds").and_then(Value::as_object);
        let mut kinds = d.kinds;
        for (i, kind) in NOTIFY_KINDS.iter().enumerate() {
            kinds[i] = bool_or(k.and_then(|k| k.get(kind.as_str())), d.kinds[i]);
        }
        Self {
            enabled: bool_or(rec.get("enabled"), d.enabled),
            sound: bool_or(rec.get("sound"), d.sound),
            kinds,
        }
    }
}

/// One inbox item.
#[derive(Debug, Clone, PartialEq)]
pub struct AttentionEvent {
    /// Feed sequence number.
    pub seq: f64,
    /// The lane.
    pub lane_id: String,
    /// The lane's display name ("An agent" when the engine hid it).
    pub lane_name: String,
    /// Why.
    pub kind: AttentionKind,
    /// Epoch ms.
    pub at: f64,
    /// `false`: an unread mark only.
    pub notify: bool,
}

/// What the user is looking at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserView<'a> {
    /// The main window has focus.
    pub focused: bool,
    /// The lane the renderer shows.
    pub viewing_lane_id: Option<&'a str>,
}

/// `wantsOsNotification`: the event, the settings and not the lane the user is looking at in a focused window.
pub fn wants_os_notification(
    ev: &AttentionEvent,
    prefs: &AttentionPrefs,
    view: UserView<'_>,
) -> bool {
    let switched_on = ev.kind.switch().is_some_and(|i| prefs.kinds[i]);
    if !ev.notify || ev.kind == AttentionKind::Failed || !prefs.enabled || !switched_on {
        return false;
    }
    !(view.focused && view.viewing_lane_id == Some(ev.lane_id.as_str()))
}

/// `attentionText`: the OS notification's `(title, body)`.
pub fn attention_text(kind: AttentionKind, lane_name: &str) -> (String, &'static str) {
    let who = if lane_name == "An agent" {
        "An agent".to_owned()
    } else {
        format!("Agent \"{lane_name}\"")
    };
    match kind {
        AttentionKind::NeedsApproval => (
            format!("{who} needs your approval"),
            "Open it to allow or deny the request.",
        ),
        AttentionKind::NeedsInput => (
            format!("{who} is waiting on you"),
            "Open it to send the next prompt.",
        ),
        AttentionKind::Stuck => (
            format!("{who} is likely stuck"),
            "A running tool call shows no activity. Open it to stop the turn or restart the agent.",
        ),
        AttentionKind::Done => (
            format!("{who} finished its turn"),
            "Open it to review the result.",
        ),
        AttentionKind::Failed => (
            format!("{who} stopped with an error"),
            "Open it to see what went wrong.",
        ),
    }
}

/// One OS notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionNotice {
    /// The lane a click opens.
    pub lane_id: String,
    /// Title.
    pub title: String,
    /// Body.
    pub body: String,
    /// No OS sound.
    pub silent: bool,
}

struct Feed<'a> {
    items: Vec<AttentionEvent>,
    epoch: &'a str,
    viewing: Option<&'a str>,
    prefs: &'a Value,
}

static NO_PREFS: Value = Value::Null;

/// `readFeed`: `None` when not a feed; items with a bad shape are dropped.
fn read_feed(raw: &Value) -> Option<Feed<'_>> {
    let d = raw.as_object()?;
    let (items, epoch) = (d.get("items")?.as_array()?, d.get("epoch")?.as_str()?);
    let items = items
        .iter()
        .filter_map(|it| {
            let i = it.as_object()?;
            Some(AttentionEvent {
                seq: i.get("seq")?.as_f64()?,
                lane_id: i.get("lane_id")?.as_str()?.to_owned(),
                lane_name: i.get("lane_name")?.as_str()?.to_owned(),
                kind: AttentionKind::parse(i.get("kind")?.as_str()?)?,
                at: i.get("at")?.as_f64()?,
                notify: i.get("notify")?.as_bool()?,
            })
        })
        .collect();
    Some(Feed {
        items,
        epoch,
        viewing: d.get("viewing").and_then(Value::as_str),
        prefs: d.get("prefs").unwrap_or(&NO_PREFS),
    })
}

/// The window and OS facts a tick reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickContext {
    /// The main window exists and has focus.
    pub focused: bool,
    /// [`super::notifier::Notifier::is_supported`].
    pub supported: bool,
}

/// The notifier's memory between polls (`createAttentionNotifier` minus the OS calls).
#[derive(Debug, Clone, Default)]
pub struct AttentionTracker {
    epoch: Option<String>,
    seen: f64,
}

impl AttentionTracker {
    /// Read one `/api/attention` reply's `data`; the notices to show, in feed order. The first reply is a baseline; a
    /// new engine epoch makes every item new.
    pub fn tick(&mut self, raw: &Value, ctx: TickContext) -> Vec<AttentionNotice> {
        let Some(feed) = read_feed(raw) else {
            return Vec::new();
        };
        let top = feed.items.iter().fold(0.0_f64, |m, i| m.max(i.seq));
        let Some(epoch) = &self.epoch else {
            self.epoch = Some(feed.epoch.to_owned());
            self.seen = top;
            return Vec::new();
        };
        if *epoch != feed.epoch {
            self.epoch = Some(feed.epoch.to_owned());
            self.seen = 0.0;
        }
        let mut fresh: Vec<&AttentionEvent> =
            feed.items.iter().filter(|i| i.seq > self.seen).collect();
        fresh.sort_by(|a, b| a.seq.total_cmp(&b.seq));
        self.seen = self.seen.max(top);
        if fresh.is_empty() || !ctx.supported {
            return Vec::new();
        }
        let prefs = AttentionPrefs::parse(feed.prefs);
        fresh
            .into_iter()
            .filter(|ev| {
                wants_os_notification(
                    ev,
                    &prefs,
                    UserView {
                        focused: ctx.focused,
                        viewing_lane_id: feed.viewing,
                    },
                )
            })
            .map(|ev| {
                let (title, body) = attention_text(ev.kind, &ev.lane_name);
                AttentionNotice {
                    lane_id: ev.lane_id.clone(),
                    title,
                    body: body.to_owned(),
                    silent: !prefs.sound,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn prefs_json(p: AttentionPrefs) -> Value {
        let mut kinds = serde_json::Map::new();
        for (i, k) in NOTIFY_KINDS.iter().enumerate() {
            kinds.insert(k.as_str().into(), p.kinds[i].into());
        }
        json!({ "enabled": p.enabled, "sound": p.sound, "kinds": kinds })
    }

    #[test]
    fn golden_attention() {
        let f: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/os/attention.json"
        ))
        .expect("fixture");
        for c in f["prefs"].as_array().expect("prefs") {
            assert_eq!(
                prefs_json(AttentionPrefs::parse(&c["raw"])),
                c["prefs"],
                "{c}"
            );
        }
        for c in f["text"].as_array().expect("text") {
            let kind = AttentionKind::parse(c["kind"].as_str().expect("kind")).expect("known");
            let (title, body) = attention_text(kind, c["name"].as_str().expect("name"));
            assert_eq!(
                (json!(title), json!(body)),
                (c["title"].clone(), c["body"].clone()),
                "{c}"
            );
        }
        for c in f["wants"].as_array().expect("wants") {
            let ev = AttentionEvent {
                seq: 1.0,
                lane_id: "L1".into(),
                lane_name: "A".into(),
                kind: AttentionKind::parse(c["kind"].as_str().expect("kind")).expect("known"),
                at: 1.0,
                notify: c["notify"].as_bool().expect("notify"),
            };
            let prefs = AttentionPrefs::parse(&c["prefs"]);
            let view = UserView {
                focused: c["focused"].as_bool().expect("f"),
                viewing_lane_id: c["viewing"].as_str(),
            };
            assert_eq!(wants_os_notification(&ev, &prefs, view), c["wants"], "{c}");
        }
    }

    fn item(seq: u32, kind: &str, lane: &str) -> Value {
        json!({ "seq": seq, "lane_id": lane, "lane_name": format!("Agent {seq}"), "kind": kind, "at": 1000 + seq, "notify": true })
    }
    fn muted(mut v: Value) -> Value {
        v["notify"] = json!(false);
        v
    }
    fn lane(seq: u32) -> String {
        format!("lane-0000000{seq}")
    }
    fn feed(items: &[Value], extra: &Value) -> Value {
        let mut f = json!({ "items": items, "epoch": "e1", "viewing": null,
            "prefs": { "enabled": true, "sound": false, "kinds": { "needs-approval": true, "needs-input": true, "stuck": true, "done": true } } });
        for (k, v) in extra.as_object().expect("extra") {
            f[k] = v.clone();
        }
        f
    }
    const SHOWN: TickContext = TickContext {
        focused: false,
        supported: true,
    };
    const NONE: [&str; 0] = [];
    fn lanes(v: &[AttentionNotice]) -> Vec<&str> {
        v.iter().map(|n| n.lane_id.as_str()).collect()
    }

    // attention_notifier.test.ts "takes the first reply as a baseline and notifies only newer items, once"
    #[test]
    fn baseline_then_newer_once() {
        let mut t = AttentionTracker::default();
        assert_eq!(
            lanes(&t.tick(
                &feed(&[item(1, "needs-approval", &lane(1))], &json!({})),
                SHOWN
            )),
            NONE
        );
        let shown = t.tick(
            &feed(
                &[
                    item(2, "needs-input", &lane(2)),
                    item(1, "needs-approval", &lane(1)),
                ],
                &json!({}),
            ),
            SHOWN,
        );
        assert_eq!(lanes(&shown), ["lane-00000002"]);
        assert_eq!(shown[0].title, "Agent \"Agent 2\" is waiting on you");
        assert_eq!(
            lanes(&t.tick(
                &feed(&[item(2, "needs-input", &lane(2))], &json!({})),
                SHOWN
            )),
            NONE
        );
    }

    // "honors the settings, unread-only events, and the sound switch"
    #[test]
    fn honors_settings_and_sound() {
        let mut t = AttentionTracker::default();
        t.tick(&feed(&[], &json!({})), SHOWN);
        let items = [
            muted(item(1, "failed", &lane(1))),
            muted(item(2, "needs-input", &lane(2))),
            item(3, "done", &lane(3)),
        ];
        assert_eq!(
            lanes(&t.tick(
                &feed(&items, &json!({ "prefs": { "kinds": { "done": false } } })),
                SHOWN
            )),
            NONE
        );
        assert_eq!(
            lanes(&t.tick(
                &feed(
                    &[item(4, "stuck", &lane(4))],
                    &json!({ "prefs": { "enabled": false } })
                ),
                SHOWN
            )),
            NONE
        );
        let a = t.tick(
            &feed(
                &[item(5, "needs-approval", &lane(5))],
                &json!({ "prefs": { "sound": true } }),
            ),
            SHOWN,
        );
        let b = t.tick(
            &feed(
                &[item(6, "done", &lane(6))],
                &json!({ "prefs": { "sound": false } }),
            ),
            SHOWN,
        );
        let got: Vec<(&str, bool)> = a
            .iter()
            .chain(&b)
            .map(|n| (n.title.as_str(), n.silent))
            .collect();
        assert_eq!(
            got,
            [
                ("Agent \"Agent 5\" needs your approval", false),
                ("Agent \"Agent 6\" finished its turn", true)
            ]
        );
    }

    // "skips the lane the user is viewing only while the window is focused"
    #[test]
    fn skips_viewed_lane_when_focused() {
        let focused = TickContext {
            focused: true,
            supported: true,
        };
        let mut t = AttentionTracker::default();
        t.tick(&feed(&[], &json!({})), focused);
        let v = json!({ "viewing": "lane-0000000a" });
        assert_eq!(
            lanes(&t.tick(
                &feed(&[item(1, "needs-approval", "lane-0000000a")], &v),
                focused
            )),
            NONE
        );
        assert_eq!(
            lanes(&t.tick(
                &feed(&[item(2, "needs-approval", "lane-0000000a")], &v),
                SHOWN
            )),
            ["lane-0000000a"]
        );
    }

    // "counts every item of a new engine epoch as new"
    #[test]
    fn new_epoch_is_new() {
        let mut t = AttentionTracker::default();
        t.tick(&feed(&[item(7, "done", &lane(7))], &json!({})), SHOWN);
        let got = t.tick(
            &feed(
                &[item(1, "needs-approval", &lane(1))],
                &json!({ "epoch": "e2" }),
            ),
            SHOWN,
        );
        assert_eq!(lanes(&got), ["lane-00000001"]);
    }

    // "shows nothing where the OS has no notifications"
    #[test]
    fn unsupported_shows_nothing() {
        let off = TickContext {
            focused: false,
            supported: false,
        };
        let mut t = AttentionTracker::default();
        t.tick(&feed(&[], &json!({})), off);
        assert_eq!(
            lanes(&t.tick(
                &feed(&[item(1, "needs-approval", &lane(1))], &json!({})),
                off
            )),
            NONE
        );
    }

    // "ignores a reply that is not an attention feed, and malformed items"
    #[test]
    fn ignores_malformed() {
        let mut t = AttentionTracker::default();
        assert_eq!(lanes(&t.tick(&Value::Null, SHOWN)), NONE);
        assert_eq!(lanes(&t.tick(&json!({ "items": "no" }), SHOWN)), NONE);
        t.tick(&feed(&[], &json!({})), SHOWN);
        let mut bad_kind = item(1, "needs-approval", &lane(1));
        bad_kind["kind"] = json!("toString");
        let mut bad_seq = item(2, "done", &lane(2));
        bad_seq["seq"] = json!("2");
        assert_eq!(
            lanes(&t.tick(&feed(&[bad_kind, bad_seq], &json!({})), SHOWN)),
            NONE
        );
    }
}
