// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Notifications" card (`secNotifications` in `desktop/renderer/app.ts`, body
//! `attentionSettingsHtml` in `desktop/renderer/attention_bell.ts`): the "Needs you" OS
//! notification switches. The preference is engine-kept (`lucid.attention.v1` in
//! `/api/ui/prefs`), so it is read from and written to the engine. Also holds the switch and
//! radio rows the other Appearance cards share.

use egui::Ui;
use lucid_ui_kit::parts::form::{Span, choice, group_label, toggle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, ready, refusal};
use super::super::form::lead;
use super::super::form::note_icon;
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// `ATTENTION_PREFS_KEY` in `desktop/attention.ts`.
const KEY: &str = "lucid.attention.v1";

/// `NOTIFY_KINDS` with `ATTENTION_KIND_LABEL` and `KIND_NOTE`.
const KINDS: [(&str, &str, &str); 4] = [
    (
        "needs-approval",
        "Needs approval",
        "an agent asks to run something only you can allow.",
    ),
    (
        "needs-input",
        "Waiting on you",
        "an agent came up and is ready for its next prompt.",
    ),
    (
        "stuck",
        "Likely stuck",
        "a running tool call shows no activity.",
    ),
    ("done", "Finished", "an agent finished its turn."),
];

/// A `set-toggle` row: a checkbox with a bold one-line title, then its description as a wrapping
/// paragraph. Returns whether the user flipped it this frame.
pub(super) fn switch(ui: &mut Ui, on: &mut bool, title: &str, desc: &str) -> bool {
    toggle(ui, on, title, &[Span::T(desc)]).changed()
}

/// A radio row in the same shape: picking it sets `cur` to `id`.
pub(super) fn radio(
    ui: &mut Ui,
    cur: &mut &'static str,
    id: &'static str,
    title: &str,
    desc: &str,
) {
    if choice(ui, *cur == id, title, &[Span::T(desc)]).clicked() {
        *cur = id;
    }
}

/// A `pscope-lbl` / `triv-lbl` group label.
pub(super) fn group(ui: &mut Ui, text: &str) {
    group_label(ui, text);
}

/// The engine-kept UI preference `key` from a `/api/ui/prefs` reply, if stored.
pub(super) fn ui_pref<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get("data")?.get("prefs")?.get(key)?.as_str()
}

/// `AttentionPrefs`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Prefs {
    enabled: bool,
    sound: bool,
    kinds: [bool; 4],
}

impl Prefs {
    /// `parseAttentionPrefs`: any missing or malformed field keeps its default.
    fn parse(raw: Option<&str>) -> Self {
        let o: Value = raw
            .and_then(|r| serde_json::from_str(r).ok())
            .unwrap_or(Value::Null);
        let bool_or = |v: Option<&Value>, d: bool| v.and_then(Value::as_bool).unwrap_or(d);
        let k = o.get("kinds").filter(|k| k.is_object());
        Self {
            enabled: bool_or(o.get("enabled"), true),
            sound: bool_or(o.get("sound"), false),
            kinds: KINDS.map(|(id, _, _)| bool_or(k.and_then(|k| k.get(id)), true)),
        }
    }

    /// Every switch, in one order.
    fn switches(&mut self) -> [&mut bool; 6] {
        let [a, b, c, d] = &mut self.kinds;
        [&mut self.enabled, &mut self.sound, a, b, c, d]
    }

    /// `serializeAttentionPrefs`.
    fn serialize(&self) -> String {
        let mut kinds = serde_json::Map::new();
        for ((id, _, _), on) in KINDS.iter().zip(self.kinds) {
            kinds.insert((*id).to_owned(), Value::Bool(on));
        }
        json!({ "enabled": self.enabled, "sound": self.sound, "kinds": kinds }).to_string()
    }
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Notifications {
        prefs: Fetch::new("/api/ui/prefs"),
        fresh: Call::default(),
        save: Call::default(),
        cur: None,
        flips: Vec::new(),
    })
}

#[derive(Debug)]
struct Notifications {
    prefs: Fetch,
    /// The read before a write: the preference may have been saved elsewhere since `prefs`.
    fresh: Call,
    save: Call,
    /// The preference as last read or set (`uiPrefs` mirror).
    cur: Option<Prefs>,
    /// The switches flipped here and not yet written, by their place in [`Prefs::switches`].
    flips: Vec<(usize, bool)>,
}

impl Notifications {
    /// Writes the flipped switches over what the engine has now, and tells what it did not take.
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let mut why = None;
        if let Some(r) = self.fresh.poll() {
            why = refusal(&r);
            if let (None, Ok(v)) = (&why, &r) {
                let mut now = Prefs::parse(ui_pref(v, KEY));
                let switches = now.switches();
                for (i, on) in self.flips.drain(..) {
                    *switches[i] = on;
                }
                let body = json!({ "key": KEY, "value": now.serialize() }).to_string();
                self.save.send(ctx, EngineCall::post("/api/ui/prefs", body));
                self.cur = Some(now);
            }
        }
        if let Some(why) = why.or_else(|| self.save.poll().as_ref().and_then(refusal)) {
            // Back to what the engine has.
            self.flips.clear();
            self.cur = None;
            self.prefs.reload(ctx);
            ctx.toast(
                ToastOpts::new("Could not save the notification settings", why)
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
            );
        }
        // One write at a time: a read while a write is out would bring the old switches back.
        if !self.flips.is_empty() && !self.fresh.busy() && !self.save.busy() {
            self.fresh.send(ctx, EngineCall::get("/api/ui/prefs"));
        }
    }
}

impl Card for Notifications {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    // Kept while a switch is being written, so it is not lost.
    fn reopen(&mut self) -> bool {
        self.prefs = Fetch::new("/api/ui/prefs");
        self.cur = None;
        self.fresh.busy() || self.save.busy()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        let load = self.prefs.poll(ctx);
        let Some(v) = ready(ui, load) else { return };
        let p = self
            .cur
            .get_or_insert_with(|| Prefs::parse(ui_pref(v, KEY)));
        lead(ui);
        let mut before = p.clone();
        switch(
            ui,
            &mut p.enabled,
            "Show system notifications",
            "LUCID tells you when an agent needs you, even while its window is in the background. Nothing is shown for the agent you are looking at.",
        );
        let enabled = p.enabled;
        ui.add_enabled_ui(enabled, |ui| {
            switch(
                ui,
                &mut p.sound,
                "Play a sound",
                "the system's notification sound.",
            );
            for ((_, label, desc), on) in KINDS.iter().zip(p.kinds.iter_mut()) {
                switch(ui, on, label, desc);
            }
        });
        note_icon(
            ui,
            "bell",
            "The Needs you bell in the title bar lists every open item, whatever these switches say. A failed or canceled turn only marks the bell.",
        );
        let mut after = p.clone();
        let changed = before.switches().into_iter().zip(after.switches());
        for (i, (was, is)) in changed.enumerate() {
            if was != is {
                self.flips.push((i, *is));
            }
        }
        self.land(ctx);
    }
}
